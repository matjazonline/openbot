//! Current company HTTP ownership, encrypted secrets and trusted operation registrations.
use super::invalid;
use super::*;
use crate::adapters::persistence::credentials::envelope::CredentialContext;
use crate::application::workflow::{
    actions::*,
    binding::{ResourceReadiness, ResourceStatus},
    http::*,
};
use secrecy::SecretString;
use serde_json::Value;
use std::collections::BTreeSet;

pub(in crate::adapters::persistence) async fn begin_http(
    persistence: &PostgresPersistence,
) -> AppResult<Transaction<'_, Postgres>> {
    let mut tx = persistence.pool.begin().await?;
    sqlx::query(
        "SELECT set_config('lock_timeout','5s',true),set_config('statement_timeout','5s',true)",
    )
    .execute(&mut *tx)
    .await?;
    Ok(tx)
}
#[path = "http_publication.rs"]
mod publication_owner;
pub use publication_owner::HttpPublicationDirectory;
pub use publication_owner::HttpPublicationSelection;
pub(super) use publication_owner::capture_on as capture_publication_on;
#[path = "http_runtime.rs"]
pub(super) mod runtime;

/// Which HTTP connections may own an unslotted operation (Plan07 G1 r2 F2).
#[derive(Debug, Clone, Copy)]
pub(super) enum ConnectionReach {
    /// Existence anywhere in the company: the support check every binding save, admission and
    /// replay runs before its reach-aware readiness check. Several units may own the operation;
    /// which one a run uses is decided within its reach (G1 r2 F2), so this mode never routes.
    Company,
    /// Connections in reach of this base department (the root when `None`); ambiguity is judged
    /// among them only, so another unit's identical operation neither stands in nor collides.
    From(Option<crate::entities::department::DepartmentId>),
}

pub(super) async fn registered_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    wanted: &publication::ToolSnapshot,
    reach: ConnectionReach,
) -> AppResult<Uuid> {
    let (anywhere, start) = match reach {
        ConnectionReach::Company => (true, None),
        ConnectionReach::From(start) => (false, start.map(|unit| unit.as_uuid())),
    };
    let mut normalized = wanted.clone();
    normalized.contract.connection = None;
    HttpOperation {
        tool: normalized.clone(),
        approval_required: false,
    }
    .validate(company)?;
    let snapshot = serde_json::to_value(normalized).map_err(|_| invalid())?;
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT operation.connection_id FROM workflow_http_operations AS operation JOIN workflow_http_connections AS connection ON connection.company_id=operation.company_id AND connection.id=operation.connection_id WHERE operation.revoked_at IS NULL AND operation.company_id=$1 AND operation.name=$2 AND operation.snapshot=$3 AND connection.enabled AND (NOT connection.bearer OR EXISTS(SELECT 1 FROM workflow_http_credentials AS credential WHERE credential.company_id=connection.company_id AND credential.connection_id=connection.id)) AND ($4 OR unit_reaches($1, COALESCE($5, (SELECT id FROM departments WHERE company_id=$1 AND is_root)), connection.unit_id)) ORDER BY operation.connection_id LIMIT 2")
        .bind(company.as_uuid()).bind(wanted.contract.name.as_str()).bind(snapshot).bind(anywhere).bind(start).fetch_all(&mut **tx).await?;
    // A tool without a binding must have exactly one owner in reach; ambiguous routing fails
    // closed. Company-wide existence does not route, so multiplicity there is not ambiguity.
    if ids.is_empty() || (!anywhere && wanted.contract.connection.is_none() && ids.len() != 1) {
        return Err(missing());
    }
    Ok(ids[0])
}

#[derive(sqlx::FromRow)]
struct ConnectionRow {
    company_id: Uuid,
    id: Uuid,
    unit_id: Uuid,
    slug: String,
    origin: String,
    enabled: bool,
    bearer: bool,
    integration: Option<Value>,
    secret_set: bool,
    revision: i64,
    access_level: i16,
}
impl ConnectionRow {
    fn decode(self) -> AppResult<HttpConnection> {
        Ok(HttpConnection {
            company: CompanyId::new(self.company_id),
            id: self.id,
            unit_id: self.unit_id,
            slug: crate::entities::value_objects::HttpConnectionSlug::parse(&self.slug)
                .map_err(|_| invalid())?,
            origin: HttpOrigin::parse(&self.origin)?,
            enabled: self.enabled,
            credential_source: match self.integration {
                Some(value) => {
                    crate::domain::integrations::authority::CredentialSource::Integration(
                        serde_json::from_value(value).map_err(|_| invalid())?,
                    )
                }
                None if self.bearer => {
                    crate::domain::integrations::authority::CredentialSource::ConnectionBearer
                }
                None => crate::domain::integrations::authority::CredentialSource::None,
            },
            secret_set: self.secret_set,
            revision: self.revision,
            access_level: crate::entities::access_level::AccessLevel::try_from(self.access_level)
                .map_err(|_| invalid())?,
        })
    }
}
const CONNECTION_SELECT: &str = "SELECT connection.company_id, connection.id, connection.unit_id, connection.slug, connection.origin, connection.enabled, connection.bearer,CASE WHEN connection.integration_grant_id IS NOT NULL THEN jsonb_build_object('account',connection.integration_account_id,'grant',connection.integration_grant_id,'authorization',connection.integration_authorization,'grant_revision',connection.integration_grant_revision) END AS integration, connection.revision, connection.access_level::smallint AS access_level, EXISTS(SELECT 1 FROM workflow_http_credentials AS credential WHERE credential.company_id=connection.company_id AND credential.connection_id=connection.id) AS secret_set FROM workflow_http_connections AS connection WHERE connection.company_id=$1 AND connection.id=$2";

pub(in crate::adapters::persistence) async fn connection_on(
    tx: &mut PgConnection,
    company: CompanyId,
    id: Uuid,
) -> AppResult<Option<HttpConnection>> {
    connection_with_locks_on(tx, company, id, super::row_locks::RowLocks::Wait).await
}

pub(in crate::adapters::persistence) async fn connection_with_locks_on(
    tx: &mut PgConnection,
    company: CompanyId,
    id: Uuid,
    locks: super::row_locks::RowLocks,
) -> AppResult<Option<HttpConnection>> {
    let sql = format!("{CONNECTION_SELECT} FOR SHARE OF connection");
    sqlx::query_as::<_, ConnectionRow>(&locks.sql(&sql))
        .bind(company.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .map(ConnectionRow::decode)
        .transpose()
}

pub(super) async fn connection_for_capture_on(
    db: &mut PgConnection,
    company: CompanyId,
    id: Uuid,
    locks: CaptureLockMode,
) -> AppResult<Option<HttpConnection>> {
    match locks {
        CaptureLockMode::ForShare => connection_on(db, company, id).await,
        CaptureLockMode::ReadOnly => sqlx::query_as::<_, ConnectionRow>(CONNECTION_SELECT)
            .bind(company.as_uuid())
            .bind(id)
            .fetch_optional(&mut *db)
            .await?
            .map(ConnectionRow::decode)
            .transpose(),
    }
}
async fn edit_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    id: Uuid,
    revision: i64,
) -> AppResult<HttpConnection> {
    lock_edit_on(tx, company, actor, id, revision)
        .await
        .map(|(_, connection)| connection)
}
/// Person locks, the connection row, then management of its unit (Plan07) before the revision
/// check, so someone outside the unit learns nothing.
async fn lock_edit_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    id: Uuid,
    revision: i64,
) -> AppResult<(crate::entities::access_level::LevelActor, HttpConnection)> {
    let level = authority::authorize_person_with_locks(
        tx,
        company,
        actor,
        super::row_locks::RowLocks::Wait,
    )
    .await?;
    sqlx::query(
        "SELECT id FROM workflow_http_connections WHERE company_id=$1 AND id=$2 FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(missing)?;
    let connection = connection_on(tx, company, id).await?.ok_or_else(missing)?;
    super::super::administration::management_role_on(
        tx,
        actor.user_id(),
        company,
        crate::application::ports::administration::ManagementTarget::Unit(
            crate::entities::department::DepartmentId::new(connection.unit_id),
        ),
    )
    .await?
    .ok_or_else(missing)?;
    if connection.revision != revision {
        return Err(conflict());
    }
    Ok((level, connection))
}
async fn revised(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    id: Uuid,
) -> AppResult<HttpConnection> {
    sqlx::query("UPDATE workflow_http_connections SET revision=revision+1 WHERE company_id=$1 AND id=$2 AND revision<9223372036854775807").bind(company.as_uuid()).bind(id).execute(&mut **tx).await?.rows_affected().eq(&1).then_some(()).ok_or_else(conflict)?;
    connection_on(tx, company, id).await?.ok_or_else(missing)
}

fn map_http_slug_conflict(error: sqlx::Error) -> AppError {
    if let sqlx::Error::Database(db) = &error
        && db.code().as_deref() == Some("23505")
        && db.constraint() == Some("workflow_http_connections_company_id_slug_key")
    {
        return AppError::Conflict(
            "An HTTP connection with that slug already exists in this company.".into(),
        );
    }
    error.into()
}

#[async_trait]
impl HttpConnections for PostgresPersistence {
    async fn list_http(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
    ) -> AppResult<Vec<HttpConnection>> {
        let mut tx = begin_http(self).await?;
        authority::authorize_person_with_locks(
            &mut tx,
            company,
            actor,
            super::row_locks::RowLocks::Wait,
        )
        .await?;
        super::super::administration::management_role_on(
            &mut tx,
            actor.user_id(),
            company,
            crate::application::ports::administration::ManagementTarget::AnyUnit,
        )
        .await?
        .ok_or_else(missing)?;
        // Only connections of units this person manages (Plan07).
        let rows=sqlx::query_as::<_,ConnectionRow>("SELECT connection.company_id,connection.id,connection.unit_id,connection.slug,connection.origin,connection.enabled,connection.bearer,CASE WHEN connection.integration_grant_id IS NOT NULL THEN jsonb_build_object('account',connection.integration_account_id,'grant',connection.integration_grant_id,'authorization',connection.integration_authorization,'grant_revision',connection.integration_grant_revision) END AS integration,connection.revision,connection.access_level::smallint AS access_level, EXISTS(SELECT 1 FROM workflow_http_credentials AS credential WHERE credential.company_id=connection.company_id AND credential.connection_id=connection.id) AS secret_set FROM workflow_http_connections AS connection WHERE connection.company_id=$1 AND unit_management_role($2,$1,connection.unit_id) IS NOT NULL ORDER BY connection.slug, connection.id LIMIT 257")
            .bind(company.as_uuid()).bind(actor.user_id()).fetch_all(&mut *tx).await?;
        if rows.len() > 256 {
            return Err(AppError::BadRequest(
                "At most 256 HTTP connections are supported".into(),
            ));
        }
        let result = rows
            .into_iter()
            .map(ConnectionRow::decode)
            .collect::<AppResult<_>>()?;
        tx.commit().await?;
        Ok(result)
    }
    async fn set_http_level(
        &self,
        command: crate::application::workflow::connection_level::ConnectionLevelCommand,
    ) -> AppResult<HttpConnection> {
        use crate::entities::access_level::may_assign_connection_level;
        let mut tx = begin_http(self).await?;
        let (actor, current) = lock_edit_on(
            &mut tx,
            command.company,
            command.actor,
            command.connection,
            command.expected_revision,
        )
        .await?;
        // The unit's manager sets it within their own level; above it is a 403 (Plan06 F10).
        may_assign_connection_level(actor, current.access_level, command.access_level)
            .map_err(|e| AppError::Forbidden(e.to_string()))?;
        sqlx::query("UPDATE workflow_http_connections SET access_level=$3::smallint,revision=revision+1 WHERE company_id=$1 AND id=$2")
            .bind(command.company.as_uuid()).bind(command.connection).bind(command.access_level.as_i16()).execute(&mut *tx).await?;
        let result = connection_on(&mut tx, command.company, command.connection)
            .await?
            .ok_or_else(missing)?;
        tx.commit().await?;
        Ok(result)
    }

    async fn create_http(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        unit: Option<crate::entities::department::DepartmentId>,
        write: HttpConnectionWrite,
    ) -> AppResult<HttpConnection> {
        use crate::application::ports::administration::ManagementTarget;
        let mut tx = begin_http(self).await?;
        authority::authorize_person_with_locks(
            &mut tx,
            company,
            actor,
            super::row_locks::RowLocks::Wait,
        )
        .await?;
        super::super::administration::management_role_on(
            &mut tx,
            actor.user_id(),
            company,
            ManagementTarget::AnyUnit,
        )
        .await?
        .ok_or_else(missing)?;
        let unit = match unit {
            Some(unit) => unit,
            None => sqlx::query_scalar::<_, Option<Uuid>>("SELECT public.default_unit($1,$2)")
                .bind(actor.user_id())
                .bind(company.as_uuid())
                .fetch_one(&mut *tx)
                .await?
                .map(crate::entities::department::DepartmentId::new)
                .ok_or_else(|| AppError::BadRequest("Choose a unit for this resource.".into()))?,
        };
        super::super::administration::management_role_on(
            &mut tx,
            actor.user_id(),
            company,
            ManagementTarget::Unit(unit),
        )
        .await?
        .ok_or_else(missing)?;
        let slug = crate::entities::value_objects::HttpConnectionSlug::parse(write.slug.as_str())
            .map_err(AppError::BadRequest)?;
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM workflow_http_connections WHERE company_id=$1",
        )
        .bind(company.as_uuid())
        .fetch_one(&mut *tx)
        .await?;
        if count >= 256 {
            return Err(invalid());
        }
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO workflow_http_connections(company_id,id,slug,origin,bearer,unit_id) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(company.as_uuid())
            .bind(id)
            .bind(slug.as_str())
            .bind(write.origin.as_str())
            .bind(write.bearer)
            .bind(unit.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(map_http_slug_conflict)?;
        let connection = connection_on(&mut tx, company, id)
            .await?
            .ok_or_else(missing)?;
        tx.commit().await?;
        Ok(connection)
    }
    async fn move_http(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        id: Uuid,
        target: crate::entities::department::DepartmentId,
    ) -> AppResult<crate::application::ports::unit_resources::MovedResource> {
        let mut tx = begin_http(self).await?;
        let moved = super::super::unit_resources::move_resource_on(
            &mut tx,
            actor,
            company,
            crate::application::ports::unit_resources::UnitResourceKind::HttpConnection,
            id,
            target,
        )
        .await?;
        tx.commit().await?;
        Ok(moved)
    }
    async fn set_http_enabled(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        id: Uuid,
        revision: i64,
        enabled: bool,
    ) -> AppResult<HttpConnection> {
        let mut tx = begin_http(self).await?;
        edit_on(&mut tx, company, actor, id, revision).await?;
        sqlx::query(
            "UPDATE workflow_http_connections SET enabled=$3 WHERE company_id=$1 AND id=$2",
        )
        .bind(company.as_uuid())
        .bind(id)
        .bind(enabled)
        .execute(&mut *tx)
        .await?;
        let result = revised(&mut tx, company, id).await?;
        tx.commit().await?;
        Ok(result)
    }
    async fn rename_http_slug(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        id: Uuid,
        revision: i64,
        slug: crate::entities::value_objects::HttpConnectionSlug,
    ) -> AppResult<HttpConnection> {
        let slug = crate::entities::value_objects::HttpConnectionSlug::parse(slug.as_str())
            .map_err(AppError::BadRequest)?;
        let mut tx = begin_http(self).await?;
        edit_on(&mut tx, company, actor, id, revision).await?;
        sqlx::query("UPDATE workflow_http_connections SET slug=$3 WHERE company_id=$1 AND id=$2")
            .bind(company.as_uuid())
            .bind(id)
            .bind(slug.as_str())
            .execute(&mut *tx)
            .await
            .map_err(map_http_slug_conflict)?;
        let result = revised(&mut tx, company, id).await?;
        tx.commit().await?;
        Ok(result)
    }
    async fn replace_http_secret(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        id: Uuid,
        revision: i64,
        secret: Option<SecretString>,
    ) -> AppResult<HttpConnection> {
        if let Some(secret) = &secret {
            validate_secret(secret)?;
        }
        let mut tx = begin_http(self).await?;
        let connection = edit_on(&mut tx, company, actor, id, revision).await?;
        if secret.is_some() && !connection.uses_owned_bearer() {
            return Err(invalid());
        }
        if let Some(secret) = secret {
            let envelope = self.credential_cipher()?.seal_envelope(
                &CredentialContext::workflow_http_credential(company.as_uuid(), id),
                &secret,
            )?;
            sqlx::query("INSERT INTO workflow_http_credentials(company_id,connection_id,envelope) VALUES($1,$2,$3) ON CONFLICT(company_id,connection_id) DO UPDATE SET envelope=EXCLUDED.envelope").bind(company.as_uuid()).bind(id).bind(envelope).execute(&mut *tx).await?;
        } else {
            sqlx::query(
                "DELETE FROM workflow_http_credentials WHERE company_id=$1 AND connection_id=$2",
            )
            .bind(company.as_uuid())
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        let result = revised(&mut tx, company, id).await?;
        tx.commit().await?;
        Ok(result)
    }
    async fn register_http_operation(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        id: Uuid,
        revision: i64,
        operation: HttpOperation,
    ) -> AppResult<HttpConnection> {
        operation.validate(company)?;
        let snapshot = serde_json::to_value(&operation.tool).map_err(|_| invalid())?;
        let mut tx = begin_http(self).await?;
        edit_on(&mut tx, company, actor, id, revision).await?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM workflow_http_operations WHERE revoked_at IS NULL AND company_id=$1 AND connection_id=$2 AND name<>$3").bind(company.as_uuid()).bind(id).bind(operation.tool.contract.name.as_str()).fetch_one(&mut *tx).await?;
        if count >= 256 {
            return Err(invalid());
        }
        sqlx::query("INSERT INTO workflow_http_operations(company_id,connection_id,name,snapshot,approval_required) VALUES($1,$2,$3,$4,$5) ON CONFLICT(company_id,connection_id,name) DO UPDATE SET snapshot=EXCLUDED.snapshot,approval_required=EXCLUDED.approval_required,revoked_at=NULL")
            .bind(company.as_uuid()).bind(id).bind(operation.tool.contract.name.as_str()).bind(snapshot).bind(operation.approval_required).execute(&mut *tx).await?;
        let result = revised(&mut tx, company, id).await?;
        tx.commit().await?;
        Ok(result)
    }
    async fn revoke_http_operation(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        id: Uuid,
        revision: i64,
        name: TypeName,
    ) -> AppResult<HttpConnection> {
        let mut tx = begin_http(self).await?;
        edit_on(&mut tx, company, actor, id, revision).await?;
        sqlx::query("UPDATE workflow_http_operations SET revoked_at=clock_timestamp() WHERE revoked_at IS NULL AND company_id=$1 AND connection_id=$2 AND name=$3").bind(company.as_uuid()).bind(id).bind(name.as_str()).execute(&mut *tx).await?;
        let result = revised(&mut tx, company, id).await?;
        tx.commit().await?;
        Ok(result)
    }
}

pub(super) async fn status_on(
    tx: &mut Transaction<'_, Postgres>,
    connection: &HttpConnection,
) -> AppResult<ResourceStatus> {
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM workflow_http_operations WHERE revoked_at IS NULL AND company_id=$1 AND connection_id=$2 ORDER BY name LIMIT 257").bind(connection.company.as_uuid()).bind(connection.id).fetch_all(&mut **tx).await?;
    if names.len() > 256 {
        return Err(invalid());
    }
    let supported_contracts = names
        .into_iter()
        .map(|name| TypeName::parse(name).map_err(|_| invalid()))
        .collect::<AppResult<BTreeSet<_>>>()?;
    Ok(ResourceStatus {
        id: RuntimeResourceId::new(connection.id),
        company_id: connection.company,
        kind: TypeName::parse("http").map_err(|_| invalid())?,
        authorized: true,
        readiness: if !connection.enabled {
            ResourceReadiness::Revoked
        } else if connection.uses_owned_bearer() && !connection.secret_set {
            ResourceReadiness::Unavailable
        } else {
            ResourceReadiness::Ready
        },
        supported_contracts,
    })
}

pub(super) async fn policy_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    id: Uuid,
    wanted: &publication::ToolSnapshot,
) -> AppResult<CurrentActionPolicy> {
    let (snapshot, approval_required): (Value, bool) = sqlx::query_as("SELECT snapshot,approval_required FROM workflow_http_operations WHERE revoked_at IS NULL AND company_id=$1 AND connection_id=$2 AND name=$3 FOR SHARE")
        .bind(company.as_uuid()).bind(id).bind(wanted.contract.name.as_str()).fetch_optional(&mut **tx).await?.ok_or_else(missing)?;
    let mut tool: publication::ToolSnapshot =
        serde_json::from_value(snapshot).map_err(|_| invalid())?;
    HttpOperation {
        tool: tool.clone(),
        approval_required,
    }
    .validate(company)?;
    tool.contract.connection = wanted.contract.connection.clone();
    if serde_json::to_value(&tool).map_err(|_| invalid())?
        != serde_json::to_value(wanted).map_err(|_| invalid())?
    {
        return Err(missing());
    }
    Ok(CurrentActionPolicy {
        tool,
        approval_required,
    })
}

pub struct HttpActionAuthority;
#[async_trait]
impl action_dispatch::SqlActionAuthority for HttpActionAuthority {
    async fn lock_current(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        authority: &ActionRunAuthority,
    ) -> AppResult<action_dispatch::LockedActionAuthority> {
        let request = authority.action.request();
        let id = http_target(&request.target)?;
        let connection = connection_on(tx, request.scope.company, id)
            .await?
            .ok_or_else(missing)?;
        let current = super::integration_authority::http_snapshot(tx, &connection).await?;
        super::integration_authority::check_snapshot(request, current)?;
        Ok(action_dispatch::LockedActionAuthority {
            resource: status_on(tx, &connection).await?,
            policy: policy_on(tx, request.scope.company, id, &request.contract).await?,
        })
    }
}
pub(super) fn http_target(target: &ActionTarget) -> AppResult<Uuid> {
    match target {
        ActionTarget::Connection {
            resource,
            resource_kind,
        }
        | ActionTarget::Local {
            resource,
            resource_kind,
        } if resource_kind.as_str() == "http" => Ok(*resource),
        _ => Err(missing()),
    }
}

impl PostgresPersistence {
    pub(crate) async fn http_for_action(
        &self,
        action: &FrozenAction,
    ) -> AppResult<(HttpConnection, PreparedAuthentication)> {
        let request = action.request();
        let company = request.scope.company;
        let id = http_target(&request.target)?;
        let mut tx = begin_http(self).await?;
        super::resources::authorize_use_on(
            &mut tx,
            company,
            WorkflowActor::authenticated(request.context.actor)?,
            id,
        )
        .await?;
        live_run_on(&mut tx, request).await?;
        super::agent_origin::current_on(&mut tx, request).await?;
        let connection = connection_on(&mut tx, company, id)
            .await?
            .ok_or_else(missing)?;
        validate_resource(request, &status_on(&mut tx, &connection).await?)?;
        if validate_current_authority(
            request,
            &policy_on(&mut tx, company, id, &request.contract).await?,
        )? != ActionAccessDecision::CurrentAccessConfirmed
            && !decisions::approvals::approved_request(&mut tx, request).await?
        {
            return Err(missing());
        }
        let current = super::integration_authority::http_snapshot(&mut tx, &connection).await?;
        super::integration_authority::check_snapshot(request, current.clone())?;
        if let Some(snapshot) = current {
            tx.commit().await?;
            return Ok((
                connection,
                PreparedAuthentication::Integration(Box::new(snapshot)),
            ));
        }
        let envelope: Option<String> = sqlx::query_scalar("SELECT envelope FROM workflow_http_credentials WHERE company_id=$1 AND connection_id=$2").bind(company.as_uuid()).bind(id).fetch_optional(&mut *tx).await?;
        let secret = envelope
            .map(|envelope| {
                self.credential_cipher()?.open_envelope(
                    &CredentialContext::workflow_http_credential(company.as_uuid(), id),
                    &envelope,
                )
            })
            .transpose()?;
        if connection.uses_owned_bearer() != secret.is_some() {
            return Err(missing());
        }
        tx.commit().await?;
        Ok((connection, PreparedAuthentication::ConnectionOwned(secret)))
    }
}

/// The action's run is still live, unexpired and owned by the frozen actor.
pub(super) fn live_run_on<'a, 'c>(
    tx: &'a mut Transaction<'c, Postgres>,
    request: &'a ActionRequest,
) -> impl std::future::Future<Output = AppResult<()>> + 'a {
    live_run_with_locks_on(tx, request, super::row_locks::RowLocks::Wait)
}

pub(super) async fn live_run_with_locks_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ActionRequest,
    locks: super::row_locks::RowLocks,
) -> AppResult<()> {
    let live: Option<Uuid> = sqlx::query_scalar(&locks.sql("SELECT id FROM workflow_runs WHERE company_id=$1 AND id=$2 AND actor_id=$3 AND state IN ('queued','running') AND deadline>clock_timestamp() FOR SHARE"))
        .bind(request.scope.company.as_uuid()).bind(request.scope.run.as_uuid()).bind(request.context.actor).fetch_optional(&mut **tx).await?;
    live.map(|_| ()).ok_or_else(missing)
}
