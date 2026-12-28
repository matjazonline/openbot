//! The module owns consent, credential compatibility and revocation. Host callbacks
//! enter this adapter only after acquiring their short host authority locks.
mod dispatch;
use super::{
    PostgresVault,
    accounts::lock_owner,
    rows::{AccountRow, COLUMNS},
    storage_error,
};
use crate::{
    adapters::persistence::credentials::envelope::CredentialContext,
    application::integrations::{grants::GrantWriter, private::InjectionMethod, *},
    domain::integrations::{authority::*, *},
};
use async_trait::async_trait;
use secrecy::ExposeSecret;
use sqlx::{PgConnection, Postgres, Transaction};
use std::sync::atomic::{AtomicBool, Ordering};
use uuid::Uuid;

const GRANT_COLUMNS: &str = "id,account_id,owner_namespace,owner_subject,host_scope,host_binding,app_id,app_policy,destination,purpose,account_authorization,revision,enabled";
#[derive(sqlx::FromRow)]
struct GrantRow {
    id: Uuid,
    account_id: Uuid,
    owner_namespace: String,
    owner_subject: String,
    host_scope: String,
    host_binding: String,
    app_id: String,
    app_policy: String,
    destination: String,
    purpose: String,
    account_authorization: i64,
    revision: i64,
    enabled: bool,
}
impl GrantRow {
    fn decode(self) -> IntegrationResult<UseGrant> {
        Ok(UseGrant {
            id: UseGrantId::new(self.id),
            account: AccountId::new(self.account_id),
            owner: AccountOwner {
                namespace: OwnerNamespace::parse(self.owner_namespace.clone())?,
                subject: OwnerSubject::parse(self.owner_subject)?,
            },
            client: OwnerNamespace::parse(self.owner_namespace)?,
            host_scope: HostBinding::parse(self.host_scope)?,
            binding: HostBinding::parse(self.host_binding)?,
            app: AppId::parse(self.app_id)?,
            app_policy: AppPolicyDigest::parse(self.app_policy)?,
            destination: ApprovedDestination::parse(self.destination)?,
            purpose: purpose(&self.purpose)?,
            account_authorization: AuthorizationRevision::new(self.account_authorization)?,
            revision: GrantRevision::new(self.revision)?,
            enabled: self.enabled,
        })
    }
}
fn purpose(value: &str) -> IntegrationResult<InvocationKind> {
    match value {
        "http" => Ok(InvocationKind::DeterministicHttp),
        "mcp" => Ok(InvocationKind::DeterministicMcp),
        _ => Err(IntegrationError::Invalid),
    }
}
pub(crate) fn purpose_name(value: InvocationKind) -> IntegrationResult<&'static str> {
    match value {
        InvocationKind::DeterministicHttp => Ok("http"),
        InvocationKind::DeterministicMcp => Ok("mcp"),
        _ => Err(IntegrationError::Denied),
    }
}
async fn account_on(
    tx: &mut Transaction<'_, Postgres>,
    owner: &AccountOwner,
    id: AccountId,
) -> IntegrationResult<ConnectedAccount> {
    lock_owner(tx, owner).await?;
    sqlx::query_as::<_,AccountRow>(&format!("SELECT {COLUMNS} FROM integration_accounts WHERE owner_namespace=$1 AND owner_subject=$2 AND id=$3 FOR UPDATE"))
        .bind(owner.namespace.as_str()).bind(owner.subject.as_str()).bind(id.as_uuid())
        .fetch_optional(&mut **tx).await.map_err(storage_error)?.ok_or(IntegrationError::NotFound)?.decode()
}
pub(super) async fn read_account_on(
    tx: &mut Transaction<'_, Postgres>,
    owner: &AccountOwner,
    id: AccountId,
) -> IntegrationResult<ConnectedAccount> {
    super::accounts::read_lock_owner(tx, owner).await?;
    sqlx::query_as::<_,AccountRow>(&format!("SELECT {COLUMNS} FROM integration_accounts WHERE owner_namespace=$1 AND owner_subject=$2 AND id=$3 FOR SHARE"))
        .bind(owner.namespace.as_str()).bind(owner.subject.as_str()).bind(id.as_uuid())
        .fetch_optional(&mut **tx).await.map_err(storage_error)?.ok_or(IntegrationError::NotFound)?.decode()
}
pub(super) async fn grant_on(db: &mut PgConnection, id: UseGrantId) -> IntegrationResult<UseGrant> {
    sqlx::query_as::<_, GrantRow>(&format!(
        "SELECT {GRANT_COLUMNS} FROM integration_use_grants WHERE id=$1"
    ))
    .bind(id.as_uuid())
    .fetch_optional(db)
    .await
    .map_err(storage_error)?
    .ok_or(IntegrationError::NotFound)?
    .decode()
}
pub(super) async fn invalidate_account(
    db: &mut PgConnection,
    id: AccountId,
) -> IntegrationResult<()> {
    sqlx::query("UPDATE integration_use_grants SET enabled=false,revision=revision+1 WHERE account_id=$1 AND enabled")
        .bind(id.as_uuid()).execute(&mut *db).await.map_err(storage_error)?;
    sqlx::query("DELETE FROM integration_account_sheets WHERE account_id=$1")
        .bind(id.as_uuid())
        .execute(db)
        .await
        .map_err(storage_error)?;
    Ok(())
}

impl PostgresVault {
    /// Atomically revokes any active `integration_use_grants` row bound to a company MCP
    /// connection inside the caller's transaction (acquiring the owner lock first, preserving
    /// host-before-module lock order). Used when an active Sheets policy edit invalidates prior consent.
    pub(crate) async fn revoke_binding_grant_on(
        tx: &mut Transaction<'_, Postgres>,
        company: Uuid,
        connection: Uuid,
    ) -> IntegrationResult<()> {
        let scope = format!("company/{company}");
        let binding = format!("mcp/{company}/{connection}");
        let owners: Vec<(String, String)> = sqlx::query_as(
            "SELECT DISTINCT owner_namespace, owner_subject
             FROM integration_use_grants
             WHERE host_scope = $1 AND host_binding = $2 AND enabled
             ORDER BY owner_namespace, owner_subject",
        )
        .bind(&scope)
        .bind(&binding)
        .fetch_all(&mut **tx)
        .await
        .map_err(storage_error)?;
        for (ns, sub) in owners {
            let owner = AccountOwner {
                namespace: OwnerNamespace::parse(ns)?,
                subject: OwnerSubject::parse(sub)?,
            };
            lock_owner(tx, &owner).await?;
        }
        sqlx::query(
            "UPDATE integration_use_grants
             SET enabled = false, revision = revision + 1
             WHERE host_scope = $1 AND host_binding = $2 AND enabled",
        )
        .bind(&scope)
        .bind(&binding)
        .execute(&mut **tx)
        .await
        .map_err(storage_error)?;
        Ok(())
    }
}
pub(super) async fn pending(
    db: &mut PgConnection,
    owner: &AccountOwner,
    scope: &HostBinding,
) -> IntegrationResult<()> {
    let denied: bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM integration_teardown_intents WHERE owner_namespace=$1 AND state IN ('pending','failed') AND (kind='owner' AND owner_subject=$2 OR host_binding=$3 AND (kind='company' OR kind='membership' AND owner_subject=$2)))")
        .bind(owner.namespace.as_str()).bind(owner.subject.as_str()).bind(scope.as_str()).fetch_one(db).await.map_err(storage_error)?;
    if denied {
        return Err(IntegrationError::Denied);
    }
    Ok(())
}
impl PostgresVault {
    /// Nonlocking metadata only. The same module-owned SQL projection serves native eligibility;
    /// neither consumer obtains a credential or permission to enter a remote effect here.
    pub(crate) async fn mcp_reference_ready_on(
        db: &mut PgConnection,
        company: uuid::Uuid,
        connection: uuid::Uuid,
        endpoint: &str,
        reference: &IntegrationReference,
    ) -> IntegrationResult<bool> {
        sqlx::query_scalar("SELECT public.integration_mcp_reference_ready($1,$2,$3,$4,$5,$6,$7)")
            .bind(company)
            .bind(connection)
            .bind(endpoint)
            .bind(reference.account.as_uuid())
            .bind(reference.authorization.get())
            .bind(reference.grant.as_uuid())
            .bind(reference.grant_revision.get())
            .fetch_one(db)
            .await
            .map_err(storage_error)
    }

    pub(crate) async fn http_reference_ready_on(
        db: &mut PgConnection,
        company: uuid::Uuid,
        connection: uuid::Uuid,
        origin: &str,
        reference: &IntegrationReference,
    ) -> IntegrationResult<bool> {
        sqlx::query_scalar("SELECT public.integration_http_reference_ready($1,$2,$3,$4,$5,$6,$7)")
            .bind(company)
            .bind(connection)
            .bind(origin)
            .bind(reference.account.as_uuid())
            .bind(reference.authorization.get())
            .bind(reference.grant.as_uuid())
            .bind(reference.grant_revision.get())
            .fetch_one(db)
            .await
            .map_err(storage_error)
    }

    pub(crate) async fn grant_metadata_on(
        db: &mut PgConnection,
        id: UseGrantId,
    ) -> IntegrationResult<UseGrant> {
        grant_on(db, id).await
    }
    pub(crate) async fn grant_metadata(&self, id: UseGrantId) -> IntegrationResult<UseGrant> {
        let mut db = self
            .persistence
            .pool()
            .acquire()
            .await
            .map_err(storage_error)?;
        grant_on(&mut db, id).await
    }
    pub(crate) async fn grant_page(
        &self,
        owner: &AccountOwner,
        account: AccountId,
        after: Option<UseGrantId>,
    ) -> IntegrationResult<GrantInspection> {
        let mut tx = self
            .persistence
            .pool()
            .begin()
            .await
            .map_err(storage_error)?;
        let current = read_account_on(&mut tx, owner, account).await?;
        let rows=sqlx::query_as::<_,GrantRow>(&format!("SELECT {GRANT_COLUMNS} FROM integration_use_grants WHERE owner_namespace=$1 AND owner_subject=$2 AND account_id=$3 AND ($4::uuid IS NULL OR id>$4) ORDER BY id LIMIT 51"))
            .bind(owner.namespace.as_str()).bind(owner.subject.as_str()).bind(account.as_uuid()).bind(after.map(UseGrantId::as_uuid))
            .fetch_all(&mut *tx).await.map_err(storage_error)?;
        let more = rows.len() > 50;
        let grants = rows
            .into_iter()
            .take(50)
            .map(GrantRow::decode)
            .collect::<IntegrationResult<Vec<_>>>()?;
        let next = more.then(|| grants.last().map(|g| g.id)).flatten();
        let mut unavailable = Vec::new();
        let mut screening_current = None;
        for grant in &grants {
            if !crate::application::integrations::manifests::is_google_mcp_app(&grant.app) {
                continue;
            }
            let accepted = match screening_current {
                Some(accepted) => accepted,
                None => {
                    let accepted = self.google_screening_current(&mut tx, account).await?;
                    screening_current = Some(accepted);
                    accepted
                }
            };
            let policy_current = match self.registry.policy(&grant.app) {
                Ok(policy) => policy == grant.app_policy,
                Err(IntegrationError::NotFound) => false,
                Err(error) => return Err(error),
            };
            if !accepted
                || !policy_current
                || current.status != AccountStatus::Ready
                || current.authorization_revision != grant.account_authorization
            {
                unavailable.push(grant.id);
            }
        }
        tx.rollback().await.map_err(storage_error)?;
        Ok(GrantInspection {
            grants,
            unavailable,
            next,
            attachment_available: true,
        })
    }
    pub(super) async fn screening_acceptance_current(
        &self,
        db: &mut PgConnection,
        account: AccountId,
        app: &AppId,
    ) -> IntegrationResult<bool> {
        if !self
            .registry
            .manifest(app)
            .is_some_and(|manifest| manifest.mcp.is_some())
        {
            return Ok(true);
        }
        self.google_screening_current(db, account).await
    }

    async fn google_screening_current(
        &self,
        db: &mut PgConnection,
        account: AccountId,
    ) -> IntegrationResult<bool> {
        let accepted: Option<String> =
            sqlx::query_scalar("SELECT screening_acceptance FROM integration_accounts WHERE id=$1")
                .bind(account.as_uuid())
                .fetch_one(db)
                .await
                .map_err(storage_error)?;
        Ok(crate::application::integrations::screening::current_acceptance(accepted.as_deref()))
    }

    pub(super) async fn require_screening_acceptance(
        &self,
        db: &mut PgConnection,
        account: AccountId,
        app: &AppId,
    ) -> IntegrationResult<()> {
        if self.screening_acceptance_current(db, account, app).await? {
            Ok(())
        } else {
            Err(IntegrationError::Denied)
        }
    }

    /// The caller already owns host locks. Keep custody locks in this same
    /// transaction until the host commits or rolls back the installation.
    pub(crate) async fn lock_confirmed_google_grant_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        expected: &UseGrant,
    ) -> IntegrationResult<()> {
        let account = read_account_on(tx, &expected.owner, expected.account).await?;
        let grant = sqlx::query_as::<_, GrantRow>(&format!(
            "SELECT {GRANT_COLUMNS} FROM integration_use_grants WHERE id=$1 FOR SHARE"
        ))
        .bind(expected.id.as_uuid())
        .fetch_optional(&mut **tx)
        .await
        .map_err(storage_error)?
        .ok_or(IntegrationError::NotFound)?
        .decode()?;
        if !grant.enabled
            || grant != *expected
            || account.status != AccountStatus::Ready
            || account.authorization_revision != grant.account_authorization
            || self.registry.policy(&grant.app)? != grant.app_policy
        {
            return Err(IntegrationError::Denied);
        }
        pending(tx, &account.owner, &grant.host_scope).await?;
        self.require_screening_acceptance(tx, account.id, &grant.app)
            .await
    }

    pub(super) async fn validate_binding_payload(
        &self,
        db: &mut PgConnection,
        account: &ConnectedAccount,
        app: &AppId,
        destination: &ApprovedDestination,
        kind: InvocationKind,
    ) -> IntegrationResult<()> {
        let registration = self.registry.get(app)?;
        registration.app.transport.kind(kind)?;
        if account.provider_id != registration.provider.id
            || account.auth_config_id != registration.config.id
            || account.auth_method != registration.provider.method
            || account.credential_schema != registration.provider.schema
            || !registration.app.destinations.is_empty()
                && !registration.app.destinations.contains(destination)
        {
            return Err(IntegrationError::Denied);
        }
        self.require_screening_acceptance(db, account.id, app)
            .await?;
        let envelope: Option<String> =
            sqlx::query_scalar("SELECT envelope FROM integration_accounts WHERE id=$1")
                .bind(account.id.as_uuid())
                .fetch_one(db)
                .await
                .map_err(storage_error)?;
        let envelope = envelope.ok_or(IntegrationError::Credential)?;
        if envelope.len() > 23000 {
            return Err(IntegrationError::Credential);
        }
        let payload = self
            .persistence
            .credential_cipher()
            .map_err(|_| IntegrationError::Credential)?
            .open_envelope(&CredentialContext::integration_account(account), &envelope)
            .map_err(|_| IntegrationError::Credential)?;
        registration
            .adapter
            .validate_use(&payload, &registration.app)?;
        // Managed entries may have no cached token at binding time. Their typed
        // adapter validates consent; only static injection needs a size check here.
        if account.auth_method == AuthMethod::StaticSecret {
            let injection = registration.adapter.injection(&payload)?;
            let max = match kind {
                InvocationKind::DeterministicHttp => {
                    crate::application::workflow::http::MAX_HTTP_SECRET
                }
                InvocationKind::DeterministicMcp => {
                    crate::domain::entities::mcp::MAX_MCP_SECRET_BYTES
                }
                _ => return Err(IntegrationError::Denied),
            };
            if injection.value.expose_secret().len() > max
                || kind == InvocationKind::DeterministicMcp
                    && !matches!(injection.method, InjectionMethod::Bearer)
            {
                return Err(IntegrationError::Invalid);
            }
        }
        Ok(())
    }
    /// The required host port calls this module gate while holding host locks.
    /// Track successful callback execution, so a host adapter cannot accidentally
    /// return success without consulting current module authority.
    pub(crate) async fn final_dispatch_guard(
        &self,
        invocation: &AuthorizedInvocation,
        context: &ExecutionContext,
    ) -> IntegrationResult<()> {
        self.dispatch_guard(invocation, context, GenerationCheck::Current)
            .await
    }
    async fn dispatch_guard(
        &self,
        invocation: &AuthorizedInvocation,
        context: &ExecutionContext,
        generation: GenerationCheck,
    ) -> IntegrationResult<()> {
        let gate = CurrentGate {
            vault: self,
            expected: invocation,
            generation,
            passed: AtomicBool::new(false),
        };
        let remaining = (invocation.deadline - chrono::Utc::now())
            .to_std()
            .map_err(|_| IntegrationError::Denied)?;
        tokio::select! { biased;
            _=context.cancellation.cancelled()=>return Err(IntegrationError::Denied),
            _=tokio::time::sleep(remaining)=>return Err(IntegrationError::Denied),
            result=context.authority.check(invocation,&gate)=>result?,
        }
        if !gate.passed.load(Ordering::Acquire) {
            return Err(IntegrationError::Denied);
        }
        Ok(())
    }
}
pub(crate) struct GrantCommit {
    pub grant: UseGrant,
    pub outcome: IntegrationResult<()>,
}

impl PostgresVault {
    /// Once the candidate has been written, retain its identity even when COMMIT returns an error.
    pub(crate) async fn create_confirmed_with_commit(
        &self,
        c: &OwnerConfirmation,
        facts: GrantAuthorityFacts,
    ) -> IntegrationResult<GrantCommit> {
        let mut tx = self
            .persistence
            .pool()
            .begin()
            .await
            .map_err(storage_error)?;
        sqlx::query("SET LOCAL lock_timeout='5s'")
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
        let account = account_on(&mut tx, c.owner.owner(), c.account).await?;
        authorize_grant(c.owner.owner(), &account, &c.owner.owner().namespace, facts)?;
        if account.authorization_revision != c.expected_authorization {
            return Err(IntegrationError::Conflict);
        }
        pending(&mut tx, &account.owner, &c.host_scope).await?;
        self.validate_binding_payload(&mut tx, &account, &c.app, &c.destination, c.purpose)
            .await?;
        let id:Uuid=sqlx::query_scalar("INSERT INTO integration_use_grants(id,account_id,owner_namespace,owner_subject,host_scope,host_binding,app_id,destination,purpose,account_authorization,app_policy,revision,enabled) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,1,true) ON CONFLICT(account_id,host_binding) DO UPDATE SET app_id=EXCLUDED.app_id,app_policy=EXCLUDED.app_policy,destination=EXCLUDED.destination,purpose=EXCLUDED.purpose,account_authorization=EXCLUDED.account_authorization,revision=integration_use_grants.revision+1,enabled=true,confirmed_at=clock_timestamp() RETURNING id")
            .bind(Uuid::new_v4()).bind(account.id.as_uuid()).bind(account.owner.namespace.as_str()).bind(account.owner.subject.as_str())
            .bind(c.host_scope.as_str()).bind(c.binding.as_str()).bind(c.app.as_str()).bind(c.destination.as_str()).bind(purpose_name(c.purpose)?).bind(account.authorization_revision.get()).bind(self.registry.policy(&c.app)?.as_str())
            .fetch_one(&mut *tx).await.map_err(storage_error)?;
        let grant = grant_on(&mut tx, UseGrantId::new(id)).await?;
        let outcome = tx.commit().await.map_err(storage_error);
        Ok(GrantCommit { grant, outcome })
    }

    pub(crate) async fn revoke_confirmed_candidate(
        &self,
        candidate: &UseGrant,
    ) -> IntegrationResult<()> {
        let mut tx = self
            .persistence
            .pool()
            .begin()
            .await
            .map_err(storage_error)?;
        sqlx::query("SET LOCAL lock_timeout='5s'")
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
        // Wait for the writer through the same owner/account locks before testing the candidate.
        // Looking up a new grant first could miss an INSERT whose commit is still finishing.
        account_on(&mut tx, &candidate.owner, candidate.account).await?;
        let revoked = revoke_grant_on(&mut tx, candidate.id, candidate.revision).await?;
        tx.commit().await.map_err(storage_error)?;
        if revoked {
            super::observations::Event::GrantRevoked.emit();
        }
        Ok(())
    }
}

#[async_trait]
impl GrantWriter for PostgresVault {
    async fn create_confirmed(
        &self,
        c: &OwnerConfirmation,
        facts: GrantAuthorityFacts,
    ) -> IntegrationResult<UseGrant> {
        let GrantCommit { grant, outcome } = self.create_confirmed_with_commit(c, facts).await?;
        outcome?;
        Ok(grant)
    }
    async fn revoke(
        &self,
        owner: &AccountOwner,
        id: UseGrantId,
        expected: GrantRevision,
    ) -> IntegrationResult<()> {
        let mut tx = self
            .persistence
            .pool()
            .begin()
            .await
            .map_err(storage_error)?;
        let grant = grant_on(&mut tx, id).await?;
        if &grant.owner != owner {
            return Err(IntegrationError::NotFound);
        }
        account_on(&mut tx, owner, grant.account).await?;
        if !revoke_grant_on(&mut tx, id, expected).await? {
            return Err(IntegrationError::Conflict);
        }
        tx.commit().await.map_err(storage_error)?;
        super::observations::Event::GrantRevoked.emit();
        Ok(())
    }
}

async fn revoke_grant_on(
    db: &mut PgConnection,
    id: UseGrantId,
    expected: GrantRevision,
) -> IntegrationResult<bool> {
    let updated = sqlx::query("UPDATE integration_use_grants SET enabled=false,revision=revision+1 WHERE id=$1 AND revision=$2")
        .bind(id.as_uuid()).bind(expected.get()).execute(db).await.map_err(storage_error)?;
    Ok(updated.rows_affected() == 1)
}

impl PostgresVault {
    /// Revokes every enabled grant attached to a company host binding (e.g. when a company
    /// administrator disables a company gateway connection). Lives inside the custody module
    /// and never exposes account credentials or metadata.
    pub(crate) async fn revoke_host_binding_grants(
        &self,
        owner_namespace: &OwnerNamespace,
        host_scope: &HostBinding,
        bindings: &[HostBinding],
    ) -> IntegrationResult<u64> {
        let mut tx = self
            .persistence
            .pool()
            .begin()
            .await
            .map_err(storage_error)?;
        sqlx::query("SET LOCAL lock_timeout='5s'")
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
        let updated = sqlx::query(
            "UPDATE integration_use_grants \
                SET enabled = false, revision = revision + 1 \
              WHERE owner_namespace = $1 AND host_scope = $2 AND host_binding = ANY($3::text[]) AND enabled = true",
        )
        .bind(owner_namespace.as_str())
        .bind(host_scope.as_str())
        .bind(bindings.iter().map(HostBinding::as_str).collect::<Vec<_>>())
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
        tx.commit().await.map_err(storage_error)?;
        let count = updated.rows_affected();
        if count > 0 {
            super::observations::Event::GrantRevoked.emit();
        }
        Ok(count)
    }
}
struct CurrentGate<'a> {
    vault: &'a PostgresVault,
    expected: &'a AuthorizedInvocation,
    passed: AtomicBool,
    generation: GenerationCheck,
}
#[derive(Clone, Copy)]
enum GenerationCheck {
    Current,
    Exact(CredentialGeneration),
}

#[async_trait]
impl crate::application::integrations::renewal::ExecutionCredentials for PostgresVault {
    async fn resolve_configuration(
        &self,
        context: &OwnerDiscoveryContext,
    ) -> crate::application::integrations::renewal::ResolutionResult<
        crate::application::integrations::renewal::ResolvedCredential,
    > {
        self.resolve_configuration_credential(context).await
    }
    async fn check_configuration(
        &self,
        context: &OwnerDiscoveryContext,
        generation: CredentialGeneration,
    ) -> IntegrationResult<()> {
        self.configuration_generation_guard(context, generation)
            .await
    }

    async fn calendar_owner_drift(
        &self,
        invocation: &AuthorizedInvocation,
        context: &ExecutionContext,
        generation: CredentialGeneration,
    ) -> IntegrationResult<()> {
        self.record_calendar_owner_drift(invocation, context, generation)
            .await
    }

    async fn check_generation(
        &self,
        invocation: &AuthorizedInvocation,
        context: &ExecutionContext,
        generation: CredentialGeneration,
    ) -> IntegrationResult<()> {
        self.dispatch_guard(invocation, context, GenerationCheck::Exact(generation))
            .await
    }

    async fn resolve_owner_sheets_credential(
        &self,
        owner: &VerifiedOwner,
        account: AccountId,
        expected: AuthorizationRevision,
        work: &ConnectWork,
    ) -> crate::application::integrations::renewal::ResolutionResult<
        crate::application::integrations::private::ResolvedOwnerCredential,
    > {
        self.resolve_owner_sheets_credential_inner(owner, account, expected, work)
            .await
    }

    async fn check_owner_sheets_generation(
        &self,
        owner: &VerifiedOwner,
        account: AccountId,
        expected: AuthorizationRevision,
        generation: CredentialGeneration,
    ) -> IntegrationResult<()> {
        self.owner_sheets_guard(owner.owner(), account, expected, Some(generation))
            .await
    }

    async fn save_verified_spreadsheets(
        &self,
        owner: &VerifiedOwner,
        account: AccountId,
        expected: AuthorizationRevision,
        generation: CredentialGeneration,
        verified: &[VerifiedSpreadsheet],
    ) -> IntegrationResult<Vec<VerifiedSpreadsheet>> {
        self.save_verified_spreadsheets_inner(owner, account, expected, generation, verified)
            .await
    }
}
#[async_trait]
impl CredentialDispatchGate for CurrentGate<'_> {
    async fn check(
        &self,
        invocation: &AuthorizedInvocation,
        host: HostAuthorityFacts,
    ) -> IntegrationResult<()> {
        if serde_json::to_value(invocation).map_err(|_| IntegrationError::Invalid)?
            != serde_json::to_value(self.expected).map_err(|_| IntegrationError::Invalid)?
        {
            return Err(IntegrationError::Denied);
        }
        if invocation.deadline <= chrono::Utc::now() {
            return Err(IntegrationError::Denied);
        }
        let mut tx = self
            .vault
            .persistence
            .pool()
            .begin()
            .await
            .map_err(storage_error)?;
        sqlx::query("SET LOCAL lock_timeout='5s'")
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
        self.vault
            .module_gate(
                &mut tx,
                &invocation.authorization,
                self.generation,
                dispatch::ModuleAuthority::Business(host, invocation.sheets.as_deref()),
            )
            .await?;
        tx.commit().await.map_err(storage_error)?;
        self.passed.store(true, Ordering::Release);
        Ok(())
    }
}

impl PostgresVault {
    pub(crate) async fn meeting_calendar_grant_on(
        tx: &mut PgConnection,
        owner: &AccountOwner,
        host_scope: &HostBinding,
        host_binding: &HostBinding,
        origin: &ApprovedDestination,
        reference: &IntegrationReference,
    ) -> IntegrationResult<Option<UseGrant>> {
        let eligible: Option<Uuid> = sqlx::query_scalar(
            "SELECT consent.id FROM integration_use_grants AS consent
             JOIN integration_accounts AS account ON (account.owner_namespace,account.owner_subject,account.id)
               =(consent.owner_namespace,consent.owner_subject,consent.account_id)
             JOIN integration_owner_states AS owner ON (owner.owner_namespace,owner.owner_subject)
               =(account.owner_namespace,account.owner_subject)
             WHERE (consent.owner_namespace,consent.owner_subject,consent.id,consent.account_id)=($1,$2,$3,$4)
                 AND (consent.host_scope,consent.host_binding,consent.destination)=($5,$6,$7)
                 AND consent.purpose='http' AND consent.revision=$8 AND consent.account_authorization=$9
                 AND account.authorization_revision=$9 AND account.status='ready'
                 AND consent.enabled AND NOT owner.retired
             FOR SHARE OF account,consent,owner",
        ).bind(owner.namespace.as_str()).bind(owner.subject.as_str())
            .bind(reference.grant.as_uuid()).bind(reference.account.as_uuid())
            .bind(host_scope.as_str()).bind(host_binding.as_str()).bind(origin.as_str())
            .bind(reference.grant_revision.get()).bind(reference.authorization.get())
            .fetch_optional(&mut *tx).await.map_err(storage_error)?;
        match eligible {
            Some(id) => grant_on(tx, UseGrantId::new(id)).await.map(Some),
            None => Ok(None),
        }
    }
}
