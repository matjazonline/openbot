//! Openbot's host consent adapter. User/company/connection locks precede module
//! locks. No credential column or token is read here.
use super::{PostgresPersistence, integrations::PostgresVault};
mod google;
mod source;
use crate::{
    adapters::integrations::owner::{client_namespace, company_binding},
    app_error::{AppError, AppResult},
    application::{
        integrations::{grants::*, *},
        use_cases::integration_binding::*,
        workflow::{CompanyId, WorkflowActor},
    },
    domain::integrations::{authority::*, *},
};
use async_trait::async_trait;
use sqlx::{Postgres, Transaction};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Clone)]
pub(crate) struct PostgresIntegrationBindings {
    pub persistence: PostgresPersistence,
    pub vault: PostgresVault,
}
impl PostgresIntegrationBindings {
    #[cfg(test)]
    pub fn new(persistence: PostgresPersistence) -> Self {
        Self {
            vault: PostgresVault::new(persistence.clone()),
            persistence,
        }
    }
}
pub(crate) fn binding(company: Uuid, connection: Uuid, kind: BindingKind) -> HostBinding {
    HostBinding::parse(format!("{}/{company}/{connection}", kind.as_str()))
        .expect("code-owned UUID binding")
}
/// Keep a failed final-consent write from replacing the grant authorizing discovery.
pub(super) fn google_discovery_binding(company: Uuid, connection: Uuid) -> HostBinding {
    HostBinding::parse(format!("mcp-discovery/{company}/{connection}"))
        .expect("code-owned UUID binding")
}

pub(super) fn mcp_binding(connection: &crate::entities::mcp::CompanyMcpConnection) -> HostBinding {
    if !connection.enabled
        && crate::application::integrations::manifests::reserved_google_mcp(
            connection.endpoint.as_str(),
        )
    {
        return google_discovery_binding(connection.company_id, connection.id);
    }
    binding(connection.company_id, connection.id, BindingKind::Mcp)
}

fn denied() -> AppError {
    AppError::Forbidden("Connection consent is unavailable or changed".into())
}
fn map_error(error: AppError) -> IntegrationError {
    match error {
        AppError::NotFound(_) | AppError::Forbidden(_) | AppError::BadRequest(_) => {
            IntegrationError::Denied
        }
        AppError::Conflict(_) => IntegrationError::Conflict,
        _ => IntegrationError::Storage,
    }
}
fn owner_id(owner: &VerifiedOwner) -> AppResult<Uuid> {
    if owner.owner().namespace != client_namespace() {
        return Err(denied());
    }
    Uuid::parse_str(owner.owner().subject.as_str()).map_err(|_| denied())
}
#[derive(sqlx::FromRow)]
struct ProposalRow {
    id: Uuid,
    company_id: Uuid,
    company_name: String,
    connection_id: Uuid,
    kind: String,
    administrator_id: Uuid,
    connection_revision: i64,
    app_id: String,
    app_policy: String,
    destination: String,
    google_consent: Option<String>,
    google_unit_id: Option<Uuid>,
    google_reviewed_tools: serde_json::Value,
    google_reviewed_sheets: serde_json::Value,
    google_policy_digest: Option<String>,
    connection_proposal_id: Option<Uuid>,
    unit_name: Option<String>,
    eligible_account: Option<Uuid>,
    intended_owner: Option<Uuid>,
}
impl ProposalRow {
    fn metadata(&self) -> AppResult<BindingProposal> {
        Ok(BindingProposal {
            id: self.id,
            company: self.company_id,
            company_name: self.company_name.clone(),
            connection: self.connection_id,
            kind: match self.kind.as_str() {
                "http" => BindingKind::Http,
                "mcp" => BindingKind::Mcp,
                _ => return Err(denied()),
            },
            destination: ApprovedDestination::parse(self.destination.clone())?,
            app: AppId::parse(self.app_id.clone())?,
            app_policy: AppPolicyDigest::parse(self.app_policy.clone())?,
            connection_revision: self.connection_revision,
            google_consent: self
                .google_consent
                .as_deref()
                .map(GoogleConsent::parse)
                .transpose()?,
            unit_name: self.unit_name.clone(),
            eligible_account: self.eligible_account.map(AccountId::new),
            reviewed_tools: serde_json::from_value(self.google_reviewed_tools.clone())
                .map_err(|_| denied())?,
            reviewed_sheets: serde_json::from_value(self.google_reviewed_sheets.clone())
                .map_err(|_| denied())?,
            policy_digest: self
                .google_policy_digest
                .clone()
                .map(AppPolicyDigest::parse)
                .transpose()?,
        })
    }
}
/// An unexpired proposal that is still open or, with `confirmed_by`, one that person already
/// confirmed: their retry re-confirms it (fix-review 3.1).
async fn proposal_on(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    confirmed_by: Option<Uuid>,
) -> AppResult<ProposalRow> {
    sqlx::query_as::<_,ProposalRow>("SELECT proposal.id,proposal.company_id,company.name AS company_name,proposal.connection_id,proposal.kind,proposal.administrator_id,proposal.connection_revision,proposal.app_id,proposal.app_policy,proposal.destination,proposal.google_consent,proposal.google_unit_id,proposal.google_reviewed_tools,proposal.google_reviewed_sheets,proposal.google_policy_digest,connection.google_proposal_id AS connection_proposal_id,unit.name AS unit_name,
        CASE WHEN proposal.google_consent='activate' THEN connection.integration_account_id END AS eligible_account,
        CASE WHEN proposal.google_consent='activate' THEN coalesce(proposal.confirmed_by,discovery.confirmed_by) END AS intended_owner
        FROM integration_binding_proposals AS proposal
        JOIN companies AS company ON company.id=proposal.company_id
        LEFT JOIN departments AS unit ON unit.company_id=proposal.company_id AND unit.id=proposal.google_unit_id
        LEFT JOIN company_mcp_connections AS connection ON proposal.kind='mcp' AND connection.company_id=proposal.company_id AND connection.id=proposal.connection_id
        LEFT JOIN integration_binding_proposals AS discovery ON discovery.id=connection.google_proposal_id
        WHERE proposal.id=$1 AND (NOT proposal.consumed OR proposal.confirmed_by=$2) AND proposal.expires_at>clock_timestamp()")
        .bind(id).bind(confirmed_by).fetch_optional(&mut **tx).await?.ok_or_else(denied)
}
pub(super) async fn member_on(
    tx: &mut Transaction<'_, Postgres>,
    company: Uuid,
    user: Uuid,
) -> AppResult<()> {
    let person:Option<Uuid>=sqlx::query_scalar("SELECT member.root_user_id FROM department_members AS member JOIN principals AS principal ON principal.company_id=member.company_id AND principal.user_id=member.root_user_id WHERE member.company_id=$1 AND member.root_user_id=$2 AND principal.kind='person' FOR SHARE OF member,principal")
        .bind(company).bind(user).fetch_optional(&mut **tx).await?;
    person.map(|_| ()).ok_or_else(denied)
}
pub(super) async fn users_on(
    tx: &mut Transaction<'_, Postgres>,
    mut ids: Vec<Uuid>,
) -> AppResult<()> {
    ids.sort_unstable();
    ids.dedup();
    let found: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM users WHERE id=ANY($1) ORDER BY id FOR SHARE")
            .bind(&ids)
            .fetch_all(&mut **tx)
            .await?;
    if found != ids {
        return Err(denied());
    }
    Ok(())
}
#[derive(sqlx::FromRow)]
struct DestinationRow {
    destination: String,
    revision: i64,
    enabled: bool,
    integration_account_id: Option<Uuid>,
    unit_id: Option<Uuid>,
}
async fn destination_on(
    tx: &mut Transaction<'_, Postgres>,
    company: Uuid,
    id: Uuid,
    kind: BindingKind,
) -> AppResult<DestinationRow> {
    let sql = match kind {
        BindingKind::Http => {
            "SELECT origin AS destination,revision,enabled,integration_account_id,unit_id FROM workflow_http_connections WHERE company_id=$1 AND id=$2 FOR UPDATE"
        }
        BindingKind::Mcp => {
            "SELECT endpoint_url AS destination,revision,enabled,integration_account_id,unit_id FROM company_mcp_connections WHERE company_id=$1 AND id=$2 AND deleted_at IS NULL FOR UPDATE"
        }
    };
    sqlx::query_as(sql)
        .bind(company)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(denied)
}
#[async_trait]
impl IntegrationBindings for PostgresIntegrationBindings {
    async fn source_info(
        &self,
        actor: Uuid,
        target: BindingTarget,
    ) -> AppResult<BindingSourceInfo> {
        Box::pin(self.inspect_source(actor, target)).await
    }
    async fn propose(&self, actor: Uuid, mut c: ProposeBinding) -> AppResult<BindingProposal> {
        let app_policy = self.vault.registry.policy(&c.app)?;
        let mut tx = self.persistence.pool().begin().await?;
        sqlx::query("SET LOCAL lock_timeout='5s'")
            .execute(&mut *tx)
            .await?;
        users_on(&mut tx, vec![actor]).await?;
        // Binding a connection to Vault configures it: its unit manager's (Plan07).
        super::unit_resources::authorize_resource_on(
            &mut tx,
            WorkflowActor::authenticated(actor)?,
            CompanyId::new(c.company),
            c.kind.unit_resource(),
            c.connection,
        )
        .await?;
        let mut current = destination_on(&mut tx, c.company, c.connection, c.kind).await?;
        if current.revision != c.expected_revision {
            return Err(denied());
        }
        if c.kind == BindingKind::Mcp
            && super::mcp::google_setup::reset_expired_on(&mut tx, c.company, c.connection).await?
        {
            current = destination_on(&mut tx, c.company, c.connection, c.kind).await?;
            c.expected_revision = current.revision;
        }
        let google = self.google_proposal_on(&mut tx, &c, &current).await?;
        if google.is_none() && !current.enabled {
            return Err(denied());
        }
        let (purpose, unit, reviewed_tools, reviewed_sheets, policy_digest) = match &google {
            Some((purpose, tools, sheets, digest)) => (
                Some(purpose.as_str()),
                current.unit_id,
                serde_json::to_value(tools).map_err(|_| denied())?,
                serde_json::to_value(sheets).map_err(|_| denied())?,
                digest.as_ref().map(|d| d.as_str().to_owned()),
            ),
            None => (
                None,
                None,
                serde_json::json!([]),
                serde_json::json!([]),
                None,
            ),
        };
        let destination = ApprovedDestination::parse(current.destination)?;
        sqlx::query("DELETE FROM integration_binding_proposals WHERE company_id=$1 AND connection_id=$2 AND kind=$3 AND (expires_at<=clock_timestamp() OR consumed)
            AND (google_consent IS NULL OR
                 (google_card_wait IS NULL AND NOT EXISTS (
                     SELECT 1 FROM company_mcp_connections AS connection
                     WHERE connection.google_proposal_id=integration_binding_proposals.id
                 )))")
            .bind(c.company).bind(c.connection).bind(c.kind.as_str()).execute(&mut *tx).await?;
        let count:i64=sqlx::query_scalar("SELECT count(*) FROM integration_binding_proposals WHERE company_id=$1 AND connection_id=$2 AND kind=$3 AND NOT consumed AND expires_at>clock_timestamp()")
            .bind(c.company).bind(c.connection).bind(c.kind.as_str()).fetch_one(&mut *tx).await?;
        if count >= 8 {
            return Err(IntegrationError::Limit.into());
        }
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO integration_binding_proposals(id,company_id,connection_id,kind,administrator_id,connection_revision,app_id,destination,app_policy,expires_at,google_consent,google_unit_id,google_reviewed_tools,google_reviewed_sheets,google_policy_digest) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,clock_timestamp()+interval '10 minutes',$10,$11,$12,$13,$14)")
            .bind(id).bind(c.company).bind(c.connection).bind(c.kind.as_str()).bind(actor).bind(c.expected_revision).bind(c.app.as_str()).bind(destination.as_str()).bind(app_policy.as_str()).bind(purpose).bind(unit).bind(reviewed_tools).bind(reviewed_sheets).bind(policy_digest).execute(&mut *tx).await?;
        let result = proposal_on(&mut tx, id, None).await?.metadata()?;
        tx.commit().await?;
        Ok(result)
    }
    async fn proposal(&self, owner: &VerifiedOwner, id: Uuid) -> AppResult<BindingProposal> {
        let user = owner_id(owner)?;
        let mut tx = self.persistence.pool().begin().await?;
        let proposal = proposal_on(&mut tx, id, Some(user)).await?;
        member_on(&mut tx, proposal.company_id, user).await?;
        let open_sheets_reconfirm = proposal.app_id == "sheets_mcp"
            && proposal.connection_proposal_id.is_none()
            && proposal.intended_owner.is_none();
        if proposal.google_consent.as_deref() == Some("activate")
            && !open_sheets_reconfirm
            && proposal.intended_owner != Some(user)
        {
            return Err(denied());
        }
        let result = proposal.metadata()?;
        tx.commit().await?;
        Ok(result)
    }
    async fn confirm(
        &self,
        owner: VerifiedOwner,
        id: Uuid,
        account: AccountId,
        authorization: AuthorizationRevision,
    ) -> AppResult<UseGrant> {
        self.confirm_screened(owner, id, account, authorization, None)
            .await
    }
    async fn confirm_screened(
        &self,
        owner: VerifiedOwner,
        id: Uuid,
        account: AccountId,
        authorization: AuthorizationRevision,
        screening_accepted: Option<AppPolicyDigest>,
    ) -> AppResult<UseGrant> {
        self.confirm_screened_with_digest(
            owner,
            id,
            account,
            authorization,
            screening_accepted,
            None,
        )
        .await
    }
    async fn confirm_screened_with_digest(
        &self,
        owner: VerifiedOwner,
        id: Uuid,
        account: AccountId,
        authorization: AuthorizationRevision,
        screening_accepted: Option<AppPolicyDigest>,
        policy_digest: Option<AppPolicyDigest>,
    ) -> AppResult<UseGrant> {
        let proposal = self.proposal(&owner, id).await?;
        if proposal.google_consent.is_some() {
            return self
                .confirm_google(
                    owner,
                    proposal,
                    account,
                    authorization,
                    screening_accepted,
                    policy_digest,
                )
                .await;
        }
        let command = OwnerConfirmation {
            owner,
            account,
            binding: binding(proposal.company, proposal.connection, proposal.kind),
            host_scope: company_binding(proposal.company),
            purpose: proposal.kind.purpose(),
            expected_authorization: authorization,
            app: proposal.app,
            destination: proposal.destination,
            host_authority: HostAuthorityReference::parse(id.to_string())?,
        };
        let service = GrantService {
            writer: Arc::new(self.vault.clone()),
            authority: Arc::new(self.clone()),
        };
        Ok(service.create_use_grant(command).await?)
    }
    async fn owner_grant_summaries(
        &self,
        owner: &VerifiedOwner,
        grants: &[UseGrant],
    ) -> AppResult<std::collections::BTreeMap<UseGrantId, OwnerGrantSummary>> {
        let mut result = std::collections::BTreeMap::new();
        let mut tx = self.persistence.pool().begin().await?;
        for grant in grants {
            if grant.owner != *owner.owner() || !grant.enabled {
                continue;
            }
            let raw = grant.binding.as_str();
            let rest = raw
                .strip_prefix("mcp/")
                .or_else(|| raw.strip_prefix("mcp-discovery/"));
            let Some((company_str, conn_str)) = rest.and_then(|s| s.split_once('/')) else {
                continue;
            };
            let (Ok(company_id), Ok(conn_id)) =
                (Uuid::parse_str(company_str), Uuid::parse_str(conn_str))
            else {
                continue;
            };
            let row: Option<(String, String, Option<String>)> = sqlx::query_as(
                "SELECT company.name, connection.slug, unit.name
                 FROM company_mcp_connections AS connection
                 JOIN companies AS company ON company.id = connection.company_id
                 LEFT JOIN departments AS unit
                   ON unit.company_id = connection.company_id AND unit.id = connection.unit_id
                 WHERE connection.company_id = $1 AND connection.id = $2
                   AND connection.deleted_at IS NULL
                   AND connection.integration_grant_id = $3
                   AND connection.integration_account_id = $4
                   AND connection.integration_grant_revision = $5",
            )
            .bind(company_id)
            .bind(conn_id)
            .bind(grant.id.as_uuid())
            .bind(grant.account.as_uuid())
            .bind(grant.revision.get())
            .fetch_optional(&mut *tx)
            .await?;
            if let Some((company_name, connection_slug, unit_name)) = row {
                let reviewed_sheets = if raw.starts_with("mcp/")
                    && crate::application::integrations::manifests::is_sheets_mcp_app(&grant.app)
                {
                    super::mcp::google_setup::sheet_grants_on(&mut tx, company_id, conn_id).await?
                } else {
                    Vec::new()
                };
                result.insert(
                    grant.id,
                    OwnerGrantSummary {
                        company_name,
                        connection_slug,
                        unit_name,
                        reviewed_sheets,
                    },
                );
            }
        }
        tx.rollback().await?;
        Ok(result)
    }
    async fn reset_google(
        &self,
        actor: Uuid,
        company: Uuid,
        connection: Uuid,
        expected_revision: i64,
    ) -> AppResult<()> {
        use super::mcp::{google_setup, lock_company};
        let mut tx = self.persistence.pool().begin().await?;
        users_on(&mut tx, vec![actor]).await?;
        lock_company(&mut tx, company).await?;
        super::unit_resources::authorize_resource_on(
            &mut tx,
            WorkflowActor::authenticated(actor)?,
            CompanyId::new(company),
            BindingKind::Mcp.unit_resource(),
            connection,
        )
        .await?;
        let current = destination_on(&mut tx, company, connection, BindingKind::Mcp).await?;
        if expected_revision != current.revision
            || google_setup::on(&mut tx, company, connection)
                .await?
                .is_none()
        {
            return Err(denied());
        }
        google_setup::reset_on(&mut tx, company, connection).await?;
        tx.commit().await?;
        Ok(())
    }
    async fn confirm_google_card(
        &self,
        command: GoogleCardConfirmation,
        notices: &crate::application::workflow::decisions::DecisionNotices,
        app_domain: &str,
    ) -> AppResult<bool> {
        Box::pin(self.settle_google_card(command, notices, app_domain)).await
    }
    async fn revoke_company_binding_grants(
        &self,
        company: Uuid,
        actor: Uuid,
        target: BindingTarget,
    ) -> AppResult<u64> {
        if target.company != company {
            return Err(AppError::NotFound("Connection not found".into()));
        }
        let mut tx = self.persistence.pool().begin().await?;
        let role = super::administration::management_role_on(
            &mut tx,
            actor,
            CompanyId::new(company),
            crate::application::ports::administration::ManagementTarget::Root,
        )
        .await?;
        if !matches!(
            role,
            Some(
                crate::application::ports::administration::ManagementRole::Owner
                    | crate::application::ports::administration::ManagementRole::Admin
            )
        ) {
            return Err(AppError::NotFound("Company not found".into()));
        }
        let current = destination_on(&mut tx, company, target.connection, target.kind).await?;
        tx.commit().await?;
        let namespace = client_namespace();
        let host_scope = company_binding(company);
        let mut bindings = vec![binding(company, target.connection, target.kind)];
        if target.kind == BindingKind::Mcp
            && crate::application::integrations::manifests::reserved_google_mcp(
                &current.destination,
            )
        {
            bindings.push(google_discovery_binding(company, target.connection));
        }
        self.vault
            .revoke_host_binding_grants(&namespace, &host_scope, &bindings)
            .await
            .map_err(Into::into)
    }
}
#[async_trait]
impl BindingAuthority for PostgresIntegrationBindings {
    async fn confirm(
        &self,
        c: OwnerConfirmation,
        writer: &dyn GrantWriter,
    ) -> IntegrationResult<UseGrant> {
        if c.host_authority.as_str().starts_with("meeting-calendar/")
            || c.host_authority
                .as_str()
                .starts_with("meeting-calendar-browse/")
        {
            return super::meetings::confirm_calendar_rule(&self.persistence, c, writer).await;
        }
        let mut tx = self
            .persistence
            .pool()
            .begin()
            .await
            .map_err(|_| IntegrationError::Storage)?;
        sqlx::query("SET LOCAL lock_timeout='5s'")
            .execute(&mut *tx)
            .await
            .map_err(|_| IntegrationError::Storage)?;
        let Consent { proposal, replay } = self.verify_consent_on(&mut tx, &c).await?;
        // Lock/consume the exact proposal after all its authoritative host owners. A replay by
        // its confirmer re-confirms the same account: the grant takes the account's current
        // authorization and the connection is reinstalled (fix-review 3.1).
        if !replay {
            let claimed=sqlx::query("UPDATE integration_binding_proposals SET consumed=true,confirmed_by=$2,confirmed_account_id=$3 WHERE id=$1 AND NOT consumed AND expires_at>clock_timestamp()")
                .bind(proposal.id).bind(owner_id(&c.owner).map_err(map_error)?).bind(c.account.as_uuid())
                .execute(&mut *tx).await.map_err(|_|IntegrationError::Storage)?;
            if claimed.rows_affected() != 1 {
                return Err(IntegrationError::Conflict);
            }
        }
        let grant = writer
            .create_confirmed(
                &c,
                GrantAuthorityFacts {
                    owner_is_member: true,
                    administrator_can_edit: true,
                    owner_confirmed: true,
                },
            )
            .await?;
        let (clear, install) = match proposal.kind {
            BindingKind::Http => (
                "DELETE FROM workflow_http_credentials WHERE company_id=$1 AND connection_id=$2",
                "UPDATE workflow_http_connections SET bearer=false,integration_account_id=$3,integration_grant_id=$4,integration_authorization=$5,integration_grant_revision=$6,revision=revision+1 WHERE company_id=$1 AND id=$2",
            ),
            BindingKind::Mcp => (
                "DELETE FROM company_mcp_credentials WHERE company_id=$1 AND connection_id=$2",
                "UPDATE company_mcp_connections SET auth_type='integration',integration_account_id=$3,integration_grant_id=$4,integration_authorization=$5,integration_grant_revision=$6,revision=revision+1,credential_revision=credential_revision+1 WHERE company_id=$1 AND id=$2",
            ),
        };
        sqlx::query(clear)
            .bind(proposal.company)
            .bind(proposal.connection)
            .execute(&mut *tx)
            .await
            .map_err(|_| IntegrationError::Storage)?;
        sqlx::query(install)
            .bind(proposal.company)
            .bind(proposal.connection)
            .bind(grant.account.as_uuid())
            .bind(grant.id.as_uuid())
            .bind(grant.account_authorization.get())
            .bind(grant.revision.get())
            .execute(&mut *tx)
            .await
            .map_err(|_| IntegrationError::Storage)?;
        tx.commit().await.map_err(|_| IntegrationError::Storage)?;
        Ok(grant)
    }
}

impl PostgresIntegrationBindings {
    async fn verify_consent_on(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        c: &OwnerConfirmation,
    ) -> IntegrationResult<Consent> {
        let user = owner_id(&c.owner).map_err(map_error)?;
        let id =
            Uuid::parse_str(c.host_authority.as_str()).map_err(|_| IntegrationError::Denied)?;
        let row = proposal_on(tx, id, Some(user)).await.map_err(map_error)?;
        let proposal = row.metadata().map_err(map_error)?;
        users_on(tx, vec![user, row.administrator_id])
            .await
            .map_err(map_error)?;
        super::unit_resources::authorize_resource_on(
            tx,
            WorkflowActor::authenticated(row.administrator_id).map_err(map_error)?,
            CompanyId::new(proposal.company),
            proposal.kind.unit_resource(),
            proposal.connection,
        )
        .await
        .map_err(map_error)?;
        member_on(tx, proposal.company, user)
            .await
            .map_err(map_error)?;
        let current = destination_on(tx, proposal.company, proposal.connection, proposal.kind)
            .await
            .map_err(map_error)?;
        let destination = ApprovedDestination::parse(current.destination)?;
        // Read again under its lock, after the connection's: a concurrent confirmation that
        // committed while this one waited is seen here, and its own retry converges.
        let state: Option<(bool, Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
            "SELECT consumed,confirmed_by,confirmed_account_id FROM integration_binding_proposals \
              WHERE id=$1 AND expires_at>clock_timestamp() FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| IntegrationError::Storage)?;
        let replay = match state {
            Some((false, _, _)) => false,
            Some((true, Some(by), Some(account)))
                if by == user && account == c.account.as_uuid() =>
            {
                true
            }
            _ => return Err(IntegrationError::Conflict),
        };
        if self.vault.registry.policy(&proposal.app)? != proposal.app_policy {
            return Err(IntegrationError::Denied);
        }
        // A first confirmation needs the connection as proposed; a replay needs it still holding
        // the account this proposal installed.
        let unchanged = if replay {
            current.integration_account_id == Some(c.account.as_uuid())
        } else {
            current.revision == proposal.connection_revision
        };
        if proposal.google_consent.is_some()
            || crate::application::integrations::manifests::reserved_google_mcp(
                destination.as_str(),
            )
            || !current.enabled
            || !unchanged
            || destination != proposal.destination
            || c.app != proposal.app
            || c.destination != destination
            || c.host_scope != company_binding(proposal.company)
            || c.binding != binding(proposal.company, proposal.connection, proposal.kind)
            || c.purpose != proposal.kind.purpose()
        {
            return Err(IntegrationError::Denied);
        }
        Ok(Consent { proposal, replay })
    }
}

struct Consent {
    proposal: BindingProposal,
    replay: bool,
}
