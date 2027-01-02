use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use super::{CompanyDb, PostgresPersistence, root_on};
use crate::{
    app_error::{AppError, AppResult},
    application::ports::sandbox::{CreateSandbox, GLOBAL_SANDBOX_LIMIT, SandboxPersistence},
    domain::workflow::CompanyId,
    entities::{
        access_level::AccessLevel,
        company::{Company, SANDBOX_SLUG_PREFIX, SandboxCompany, SandboxKind},
        department::DepartmentId,
        transport::PrincipalId,
    },
    use_cases::company::company_not_found,
};

#[derive(sqlx::FromRow)]
struct SandboxRow {
    company_id: Uuid,
    source_company_id: Uuid,
    created_by_user_id: Uuid,
    kind: String,
    label: String,
    base_blueprint_digest: Option<String>,
    setup_snapshot_digest: Option<String>,
    access_level_ceiling: i16,
    expires_at: DateTime<Utc>,
    locked_by_eval_run_id: Option<Uuid>,
    status: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl TryFrom<SandboxRow> for SandboxCompany {
    type Error = AppError;

    fn try_from(row: SandboxRow) -> AppResult<Self> {
        Ok(Self {
            company_id: CompanyId::new(row.company_id),
            source_company_id: CompanyId::new(row.source_company_id),
            created_by_user_id: row.created_by_user_id,
            kind: row
                .kind
                .parse()
                .map_err(|error: &str| AppError::Internal(error.into()))?,
            label: row.label,
            base_blueprint_digest: row.base_blueprint_digest,
            setup_snapshot_digest: row.setup_snapshot_digest,
            access_level_ceiling: AccessLevel::try_from(row.access_level_ceiling)
                .map_err(|error| AppError::Internal(error.into()))?,
            expires_at: row.expires_at,
            locked_by_eval_run_id: row.locked_by_eval_run_id,
            status: row
                .status
                .parse()
                .map_err(|error: &str| AppError::Internal(error.into()))?,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}

const LIFECYCLE_COLUMNS: &str = "company_id, source_company_id, created_by_user_id, kind, label, \
    base_blueprint_digest, setup_snapshot_digest, access_level_ceiling::smallint, expires_at, \
    locked_by_eval_run_id, status, created_at, updated_at";

pub(in crate::adapters::persistence) async fn require_production_on(
    db: &mut PgConnection,
    company: Uuid,
) -> AppResult<()> {
    if !company_is_production_on(db, company).await? {
        return Err(company_not_found());
    }
    Ok(())
}

pub(in crate::adapters::persistence) async fn company_is_production_on(
    db: &mut PgConnection,
    company: Uuid,
) -> AppResult<bool> {
    sqlx::query_scalar("SELECT company_is_production($1)")
        .bind(company)
        .fetch_one(db)
        .await
        .map_err(Into::into)
}

/// Scope-only half of the HTTP/MCP destination policy, before credentials or client entry.
/// A production request still needs the ordinary endpoint and DNS policy at the transport.
pub(in crate::adapters::persistence) async fn require_business_destination_on(
    db: &mut PgConnection,
    company: Uuid,
) -> AppResult<()> {
    if company_is_production_on(db, company).await? {
        return Ok(());
    }
    crate::adapters::mcp::policy::EndpointPolicy::deny_all()
        .validate_scope()
        .map_err(|_| AppError::BadRequest("Sandbox business destination is prohibited".into()))
}

pub(in crate::adapters::persistence) async fn require_live_credentials_on(
    db: &mut PgConnection,
    company: Uuid,
) -> AppResult<()> {
    let production: Option<bool> =
        sqlx::query_scalar("SELECT company_is_production(id) FROM companies WHERE id=$1")
            .bind(company)
            .fetch_optional(db)
            .await?;
    match production {
        Some(true) => Ok(()),
        Some(false) => Err(crate::app_error::SandboxFailure::CredentialRefused.into()),
        None => Err(company_not_found()),
    }
}

pub(in crate::adapters::persistence) async fn lock_source(
    tx: &mut PgConnection,
    source: Uuid,
) -> AppResult<()> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM companies WHERE id=$1 AND kind='production' FOR NO KEY UPDATE",
    )
    .bind(source)
    .fetch_optional(tx)
    .await?
    .ok_or_else(company_not_found)?;
    Ok(())
}

async fn admit_creation(tx: &mut PgConnection, command: &CreateSandbox) -> AppResult<()> {
    lock_creation_account(tx, command.creator).await?;
    lock_source(tx, command.source.as_uuid()).await?;
    verify_creation_access(tx, command).await?;
    check_source_capacity(tx, command.source, command.kind, None).await?;
    lock_creation_capacity(tx).await?;
    check_deployment_capacity(tx, None).await
}

pub(in crate::adapters::persistence) async fn lock_creation_account(
    tx: &mut PgConnection,
    creator: Uuid,
) -> AppResult<()> {
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM users WHERE id=$1 FOR SHARE")
        .bind(creator)
        .fetch_optional(tx)
        .await?
        .ok_or_else(company_not_found)?;
    Ok(())
}

async fn verify_creation_access(tx: &mut PgConnection, command: &CreateSandbox) -> AppResult<()> {
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM membership_of($1,$2) AS member
            WHERE member.role IN ('owner','admin') AND member.content_access_level >= $3)",
    )
    .bind(command.creator)
    .bind(command.source.as_uuid())
    .bind(command.ceiling.as_i16())
    .fetch_one(&mut *tx)
    .await?;
    if !allowed {
        return Err(company_not_found());
    }
    Ok(())
}

async fn check_source_capacity(
    tx: &mut PgConnection,
    source: CompanyId,
    kind: SandboxKind,
    candidate: Option<CompanyId>,
) -> AppResult<()> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sandbox_companies WHERE source_company_id=$1 AND kind=$2
           AND company_id IS DISTINCT FROM $3",
    )
    .bind(source.as_uuid())
    .bind(kind.company_kind().as_str())
    .bind(candidate.map(CompanyId::as_uuid))
    .fetch_one(tx)
    .await?;
    if count >= kind.per_source_limit() {
        return Err(AppError::Conflict(
            "This company has reached its sandbox limit.".into(),
        ));
    }
    Ok(())
}

async fn lock_creation_capacity(tx: &mut PgConnection) -> AppResult<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('openbot sandbox creation', 0))")
        .execute(tx)
        .await?;
    Ok(())
}

async fn check_deployment_capacity(
    tx: &mut PgConnection,
    candidate: Option<CompanyId>,
) -> AppResult<()> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sandbox_companies WHERE company_id IS DISTINCT FROM $1",
    )
    .bind(candidate.map(CompanyId::as_uuid))
    .fetch_one(tx)
    .await?;
    if count >= GLOBAL_SANDBOX_LIMIT {
        return Err(AppError::Conflict(
            "The deployment has reached its sandbox limit.".into(),
        ));
    }
    Ok(())
}

pub(crate) async fn create_sandbox_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateSandbox,
) -> AppResult<(Company, SandboxCompany)> {
    command.validate()?;
    admit_creation(tx, command).await?;
    create_admitted_on(tx, command).await
}

async fn create_admitted_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &CreateSandbox,
) -> AppResult<(Company, SandboxCompany)> {
    let id = Uuid::new_v4();
    let kind = command.kind.company_kind().as_str();
    let slug = format!("{SANDBOX_SLUG_PREFIX}{}", id.simple());
    let company = Company::try_from(sqlx::query_as::<_, CompanyDb>(
        "INSERT INTO companies (id, user_id, name, slug, kind, source_company_id, default_add_3rd_party)
         VALUES ($1,$2,$3,$4,$5,$6,false)
         RETURNING id, user_id, name, slug::text, kind, source_company_id, default_add_3rd_party,
                   allow_agent_procedures, avatar_url, created_at",
    )
    .bind(id).bind(command.creator).bind(command.label.trim()).bind(slug).bind(kind)
    .bind(command.source.as_uuid()).fetch_one(&mut **tx).await?)?;
    let lifecycle = sqlx::query_as::<_, SandboxRow>(&format!(
        "INSERT INTO sandbox_companies (company_id, kind, source_company_id, created_by_user_id,
            label, access_level_ceiling, expires_at, status)
         VALUES ($1,$2,$3,$4,$5,$6,statement_timestamp() + $7::bigint * interval '1 millisecond','creating')
         RETURNING {LIFECYCLE_COLUMNS}",
    ))
    .bind(id).bind(kind).bind(command.source.as_uuid()).bind(command.creator)
    .bind(command.label.trim()).bind(command.ceiling.as_i16()).bind(command.ttl.num_milliseconds())
    .fetch_one(&mut **tx).await?;
    super::bootstrap_root_on(tx, &company).await?;
    Ok((company, lifecycle.try_into()?))
}

/// A fresh sandbox and the only transaction that can authorize its setup bindings.
pub struct SandboxBindingSetup<'a, 'db> {
    tx: &'a mut Transaction<'db, Postgres>,
    authority: BindingSetupAuthority,
    pending_attempt_admission: bool,
}

pub(in crate::adapters::persistence) struct BindingSetupAuthority {
    company: CompanyId,
    source: CompanyId,
    creator: Uuid,
    kind: SandboxKind,
}

impl BindingSetupAuthority {
    pub(in crate::adapters::persistence) async fn verify_on(
        &self,
        db: &mut PgConnection,
        company: CompanyId,
        creator: Uuid,
    ) -> AppResult<Uuid> {
        self.verified_source_on(db, company, creator, None)
            .await
            .map(|(source, _)| source)
    }

    /// Check the exact unit of a resource owned by this installation, and retain the creator's
    /// current source role for the owning audit. There is no interactive target membership yet.
    pub(in crate::adapters::persistence) async fn verify_unit_on(
        &self,
        db: &mut PgConnection,
        company: CompanyId,
        actor: crate::application::workflow::WorkflowActor,
        unit: DepartmentId,
    ) -> AppResult<crate::application::ports::administration::ManagementRole> {
        let (_, role) = self
            .verified_source_on(db, company, actor.user_id(), Some(unit))
            .await?;
        use crate::application::ports::administration::ManagementRole;
        Ok(if role == "owner" {
            ManagementRole::Owner
        } else {
            ManagementRole::Admin
        })
    }

    async fn verified_source_on(
        &self,
        db: &mut PgConnection,
        company: CompanyId,
        creator: Uuid,
        unit: Option<DepartmentId>,
    ) -> AppResult<(Uuid, String)> {
        if self.company != company || self.creator != creator {
            return Err(company_not_found());
        }
        sqlx::query_as(
            "SELECT sandbox.source_company_id,member.role FROM sandbox_companies AS sandbox
             JOIN LATERAL membership_of($3,$2) AS member ON member.role IN ('owner','admin')
             WHERE sandbox.company_id=$1 AND sandbox.source_company_id=$2
               AND sandbox.created_by_user_id=$3 AND sandbox.kind=$4 AND sandbox.status='creating'
               AND sandbox.creation_xact=pg_current_xact_id() AND sandbox.expires_at>clock_timestamp()
               AND member.content_access_level >= sandbox.access_level_ceiling
               AND ($5::uuid IS NULL OR EXISTS (SELECT 1 FROM departments AS unit
                      WHERE unit.company_id=$1 AND unit.id=$5 AND unit.archived_at IS NULL))
             FOR UPDATE OF sandbox",
        ).bind(self.company.as_uuid()).bind(self.source.as_uuid()).bind(self.creator)
            .bind(self.kind.company_kind().as_str()).bind(unit.map(DepartmentId::as_uuid))
            .fetch_optional(db).await?.ok_or_else(company_not_found)
    }
}

impl<'a, 'db> SandboxBindingSetup<'a, 'db> {
    pub async fn create(
        tx: &'a mut Transaction<'db, Postgres>,
        command: &CreateSandbox,
    ) -> AppResult<Self> {
        let (company, _) = create_sandbox_on(tx, command).await?;
        Self::for_creation(tx, command, company, false).await
    }

    pub(in crate::adapters::persistence) async fn stage_attempt(
        tx: &'a mut Transaction<'db, Postgres>,
        command: &CreateSandbox,
    ) -> AppResult<Self> {
        command.validate()?;
        if command.kind != SandboxKind::Attempt {
            return Err(company_not_found());
        }
        lock_creation_account(tx, command.creator).await?;
        sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM companies WHERE id=$1 AND kind='production' FOR KEY SHARE",
        )
        .bind(command.source.as_uuid())
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(company_not_found)?;
        verify_creation_access(tx, command).await?;
        check_source_capacity(tx, command.source, command.kind, None).await?;
        check_deployment_capacity(tx, None).await?;
        for (namespace, limit) in [
            (
                format!("openbot attempt stage source {}", command.source.as_uuid()),
                command.kind.per_source_limit(),
            ),
            (
                "openbot attempt stage deployment".to_owned(),
                GLOBAL_SANDBOX_LIMIT,
            ),
        ] {
            // EXISTS stops on the first successful try, retaining exactly one transaction slot.
            let acquired: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM generate_series(1::bigint,$1) AS slot
                   WHERE pg_try_advisory_xact_lock(hashtextextended($2 || ':' || slot::text,0)))",
            )
            .bind(limit)
            .bind(namespace)
            .fetch_one(&mut **tx)
            .await?;
            if !acquired {
                return Err(AppError::Conflict(
                    "Sandbox attempt setup is at capacity. Retry the same request.".into(),
                ));
            }
        }
        let (company, _) = create_admitted_on(tx, command).await?;
        Self::for_creation(tx, command, company, true).await
    }

    async fn for_creation(
        tx: &'a mut Transaction<'db, Postgres>,
        command: &CreateSandbox,
        company: Company,
        pending_attempt_admission: bool,
    ) -> AppResult<Self> {
        sqlx::query("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
            .bind(company.id)
            .execute(&mut **tx)
            .await?;
        let authority = BindingSetupAuthority {
            company: CompanyId::new(company.id),
            source: command.source,
            creator: command.creator,
            kind: command.kind,
        };
        authority
            .verify_on(tx, authority.company, authority.creator)
            .await?;
        Ok(Self {
            tx,
            authority,
            pending_attempt_admission,
        })
    }

    pub(in crate::adapters::persistence) async fn admit_staged_attempt(
        &mut self,
        snapshot: &str,
        eval_run: Uuid,
    ) -> AppResult<()> {
        if !self.pending_attempt_admission {
            return Err(company_not_found());
        }
        lock_creation_capacity(self.tx).await?;
        lock_attempt_publication_source(self.tx, self.authority.source).await?;
        self.authority
            .verify_on(self.tx, self.authority.company, self.authority.creator)
            .await?;
        let frozen_scope: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sandbox_companies AS attempt
                JOIN sandbox_setup_snapshots AS snapshot ON (snapshot.source_company_id,snapshot.digest)=
                    (attempt.source_company_id,attempt.setup_snapshot_digest)
               WHERE attempt.company_id=$1 AND attempt.source_company_id=$2
                 AND snapshot.digest=$3 AND attempt.locked_by_eval_run_id=$4
                 AND snapshot.ceiling=attempt.access_level_ceiling)",
        )
        .bind(self.authority.company.as_uuid())
        .bind(self.authority.source.as_uuid())
        .bind(snapshot)
        .bind(eval_run)
        .fetch_one(&mut **self.tx)
        .await?;
        if !frozen_scope {
            return Err(company_not_found());
        }
        let candidate = Some(self.authority.company);
        check_source_capacity(
            self.tx,
            self.authority.source,
            self.authority.kind,
            candidate,
        )
        .await?;
        check_deployment_capacity(self.tx, candidate).await?;
        self.pending_attempt_admission = false;
        Ok(())
    }

    pub fn company(&self) -> CompanyId {
        self.authority.company
    }

    pub fn transaction(&mut self) -> &mut Transaction<'db, Postgres> {
        self.tx
    }

    pub(in crate::adapters::persistence) fn parts(
        &mut self,
    ) -> (&mut Transaction<'db, Postgres>, &BindingSetupAuthority) {
        (self.tx, &self.authority)
    }

    pub async fn save_binding(
        &mut self,
        command: &crate::application::workflow::lifecycle::PreparedBinding,
    ) -> AppResult<()> {
        super::super::workflow::save_setup_binding_on(self.tx, command, &self.authority).await
    }

    pub async fn save_response(
        &mut self,
        command: &crate::application::workflow::channel_reply::ConfigureChannelReply,
        member: Option<PrincipalId>,
    ) -> AppResult<()> {
        super::super::workflow::save_setup_response_on(self.tx, command, member, &self.authority)
            .await
    }

    pub async fn publish(self) -> AppResult<()> {
        if self.pending_attempt_admission {
            return Err(company_not_found());
        }
        let company = self.authority.company;
        self.authority
            .verify_on(self.tx, company, self.authority.creator)
            .await?;
        sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=$1")
            .bind(company.as_uuid())
            .execute(&mut **self.tx)
            .await?;
        Ok(())
    }
}

pub(in crate::adapters::persistence) async fn lock_attempt_publication_source(
    tx: &mut PgConnection,
    source: CompanyId,
) -> AppResult<()> {
    // The global gate comes first on this path. NOWAIT prevents waiting on a source writer
    // that holds the row and is trying to acquire the global gate in the ordinary order.
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM companies WHERE id=$1 AND kind='production' FOR NO KEY UPDATE NOWAIT",
    )
    .bind(source.as_uuid())
    .fetch_optional(tx)
    .await
    .map_err(|error| match &error {
        sqlx::Error::Database(db) if db.code().as_deref() == Some("55P03") => AppError::Conflict(
            "The production company is busy. Retry the same setup request.".into(),
        ),
        _ => error.into(),
    })?
    .ok_or_else(company_not_found)?;
    Ok(())
}

pub(crate) async fn create_standin_on(
    tx: &mut Transaction<'_, Postgres>,
    sandbox: CompanyId,
    source_principal: PrincipalId,
) -> AppResult<PrincipalId> {
    let source = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT lifecycle.source_company_id, person.display_label FROM sandbox_companies AS lifecycle
         JOIN principals AS person ON person.company_id=lifecycle.source_company_id
         WHERE lifecycle.company_id=$1 AND lifecycle.status='creating' AND person.id=$2
           AND person.kind='person' FOR SHARE OF lifecycle,person",
    )
    .bind(sandbox.as_uuid()).bind(source_principal.as_uuid())
    .fetch_optional(&mut **tx).await?.ok_or_else(company_not_found)?;
    insert_standin_on(tx, sandbox, source_principal, source.0, &source.1).await
}

/// The snapshot retains the previously authorized label. The source edge still has to resolve
/// to the original live person, and setup authority must own this exact creating transaction.
pub(in crate::adapters::persistence) async fn create_setup_standin_on(
    tx: &mut Transaction<'_, Postgres>,
    proof: &BindingSetupAuthority,
    sandbox: CompanyId,
    actor: crate::application::workflow::WorkflowActor,
    source_principal: PrincipalId,
    label: &str,
) -> AppResult<PrincipalId> {
    let source = proof.verify_on(tx, sandbox, actor.user_id()).await?;
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM principals WHERE company_id=$1 AND id=$2 AND kind='person' FOR SHARE",
    )
    .bind(source)
    .bind(source_principal.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(company_not_found)?;
    insert_standin_on(tx, sandbox, source_principal, source, label).await
}

async fn insert_standin_on(
    tx: &mut Transaction<'_, Postgres>,
    sandbox: CompanyId,
    source_principal: PrincipalId,
    source: Uuid,
    label: &str,
) -> AppResult<PrincipalId> {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO principals (id,company_id,kind,display_label) VALUES ($1,$2,'standin',$3)",
    )
    .bind(id)
    .bind(sandbox.as_uuid())
    .bind(label)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO sandbox_standins (company_id,principal_id,source_company_id,source_principal_id)
         VALUES ($1,$2,$3,$4)",
    )
    .bind(sandbox.as_uuid()).bind(id).bind(source).bind(source_principal.as_uuid())
    .execute(&mut **tx).await?;
    Ok(PrincipalId::new(id))
}

#[async_trait]
impl SandboxPersistence for PostgresPersistence {
    async fn create_sandbox(
        &self,
        command: &CreateSandbox,
    ) -> AppResult<(Company, SandboxCompany)> {
        let mut tx = super::super::agent_publication::begin_bounded(self).await?;
        let created = create_sandbox_on(&mut tx, command).await?;
        tx.commit().await?;
        Ok(created)
    }

    async fn create_standin(
        &self,
        sandbox: CompanyId,
        source_principal: PrincipalId,
    ) -> AppResult<PrincipalId> {
        let mut tx = super::super::agent_publication::begin_bounded(self).await?;
        let principal = create_standin_on(&mut tx, sandbox, source_principal).await?;
        tx.commit().await?;
        Ok(principal)
    }

    async fn list_sandboxes(
        &self,
        source: CompanyId,
        caller: Uuid,
    ) -> AppResult<Vec<SandboxCompany>> {
        let authority: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM membership_of($1,$2) AS member
                 JOIN companies AS company ON company.id = member.company_id
                 WHERE company.kind = 'production' AND member.role IN ('owner','admin'))",
        )
        .bind(caller)
        .bind(source.as_uuid())
        .fetch_one(self.pool())
        .await?;
        if !authority {
            return Err(company_not_found());
        }
        let rows = sqlx::query_as::<_, SandboxRow>(&format!(
            "SELECT {LIFECYCLE_COLUMNS} FROM sandbox_companies
             WHERE source_company_id=$1 AND sandbox_operator_allowed($2, company_id)
             ORDER BY created_at DESC, company_id DESC",
        ))
        .bind(source.as_uuid())
        .bind(caller)
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(TryInto::try_into).collect()
    }
}

pub(super) enum OperatorRole {
    Owner,
    Admin,
}

pub(super) async fn insert_operator_on(
    db: &mut PgConnection,
    company: Uuid,
    root: DepartmentId,
    user: Uuid,
    role: OperatorRole,
) -> AppResult<PrincipalId> {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO principals (id, company_id, kind, user_id, display_label)
         SELECT $1,$2,'person',account.id,account.username::text FROM users AS account WHERE account.id=$3",
    )
    .bind(id).bind(company).bind(user).execute(&mut *db).await?;
    let (role, level) = match role {
        OperatorRole::Owner => ("owner", AccessLevel::MAX),
        OperatorRole::Admin => ("admin", AccessLevel::PUBLIC),
    };
    sqlx::query(
        "INSERT INTO department_members (company_id, department_id, principal_id, access_level) VALUES ($1,$2,$3,$4)",
    )
    .bind(company).bind(root.as_uuid()).bind(id).bind(level.as_i16()).execute(&mut *db).await?;
    sqlx::query(
        "INSERT INTO department_roles (company_id, department_id, principal_id, role) VALUES ($1,$2,$3,$4)",
    )
    .bind(company).bind(root.as_uuid()).bind(id).bind(role).execute(db).await?;
    Ok(PrincipalId::new(id))
}

pub(in crate::adapters::persistence) async fn enter_operator(
    persistence: &PostgresPersistence,
    user: Uuid,
    company: Uuid,
) -> AppResult<()> {
    let source: Option<Uuid> = sqlx::query_scalar(
        "SELECT sandbox.source_company_id FROM sandbox_companies AS sandbox
         WHERE sandbox.company_id=$2 AND sandbox_operator_allowed($1,$2)
         AND NOT EXISTS (SELECT 1 FROM membership_of($1,$2))",
    )
    .bind(user)
    .bind(company)
    .fetch_optional(persistence.pool())
    .await?;
    let Some(source) = source else {
        return Ok(());
    };
    let mut tx = super::super::agent_publication::begin_bounded(persistence).await?;
    let account: Option<Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE id=$1 FOR SHARE")
        .bind(user)
        .fetch_optional(&mut *tx)
        .await?;
    if account.is_none() {
        return Ok(());
    }
    lock_source(&mut tx, source).await?;
    sqlx::query("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
        .bind(company)
        .fetch_optional(&mut *tx)
        .await?;
    let requires_entry: bool = sqlx::query_scalar(
        "SELECT sandbox_operator_allowed($1,$2) AND NOT EXISTS (SELECT 1 FROM membership_of($1,$2))",
    )
    .bind(user).bind(company).fetch_one(&mut *tx).await?;
    if requires_entry {
        let root = root_on(&mut tx, CompanyId::new(company)).await?;
        insert_operator_on(&mut tx, company, root, user, OperatorRole::Admin).await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
#[path = "sandbox_tests.rs"]
mod tests;
