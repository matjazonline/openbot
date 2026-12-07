//! Channel bindings and their append-only history.
//!
//! Creating a binding and recording that it was created are one transaction, and so are changing
//! its status and recording that change. Anything less would let a link exist with no record of
//! who made it — which for a private provider conversation is the record of a read grant to
//! everyone in that conversation.

use async_trait::async_trait;
use uuid::Uuid;

use super::{
    AuditEventDb, BindingDb, active_binding_select, binding_select, encoded_provenance,
    stored_reason,
};
use crate::adapters::persistence::PostgresPersistence;
use crate::app_error::AppError;
use crate::app_error::AppResult;
use crate::application::ports::integration::BindingStatusChange;
use crate::application::ports::integration::BindingWrite;
use crate::application::ports::integration::ChannelBindingPersistence;
use crate::application::ports::integration::InboundEndpoint;
use crate::application::ports::integration::MAX_BINDING_AUDIT_EVENTS;
use crate::entities::creation::CreationProvenance;
use crate::entities::transport::BindingAuditAction;
use crate::entities::transport::BindingAuditEvent;
use crate::entities::transport::BindingChangeReason;
use crate::entities::transport::ChannelBinding;
use crate::entities::transport::ChannelBindingId;

/// The Postgres unique-violation class. A binding write hits it when two channels try to claim the
/// same external endpoint, which is ordinary contention rather than a fault.
const UNIQUE_VIOLATION: &str = "23505";

#[async_trait]
impl ChannelBindingPersistence for PostgresPersistence {
    async fn create_binding(&self, write: BindingWrite) -> AppResult<ChannelBinding> {
        write.validate()?;
        let created_by = encoded_provenance(&write.created_by)?;
        let access_snapshot = serde_json::to_value(&write.access_snapshot)
            .map_err(|error| AppError::Internal(error.to_string()))?;
        let mut transaction = self.pool.begin().await.map_err(AppError::from)?;
        // Plan08 02B.4: no transport binding is linked to a desk of an archived unit.
        if let Some(desk) = write.target.desk_id() {
            let company = crate::domain::workflow::CompanyId::new(write.company_id);
            crate::adapters::persistence::department::require_active_desk_on(
                &mut transaction,
                company,
                desk,
            )
            .await?;
        }

        // Plan03 WM-P01-D1 §D1.2(2): the granting user on a non-email binding must belong to this company.
        if let Some(grant) = &write.access_grant {
            let member: bool =
                sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM public.membership_of($1, $2))")
                    .bind(grant.granted_by_user_id)
                    .bind(write.company_id)
                    .fetch_one(&mut *transaction)
                    .await
                    .map_err(AppError::from)?;
            if !member {
                return Err(AppError::Forbidden(
                    "Binding consent must be recorded by an active member of this company.".into(),
                ));
            }
        }

        let (granted_by_user_id, granted_at, external_conversation_kind, observed_member_count) =
            match &write.access_grant {
                Some(grant) => (
                    Some(grant.granted_by_user_id),
                    Some(grant.granted_at),
                    Some(grant.external_conversation_kind.as_str()),
                    Some(i32::try_from(grant.observed_member_count).map_err(|_| {
                        AppError::BadRequest("observed_member_count exceeds supported range".into())
                    })?),
                ),
                None => (None, None, None, None),
            };

        let query = format!(
            r#"INSERT INTO channel_bindings
                   (id, company_id, channel_id, installation_id, transport, namespace,
                    external_endpoint_key, display_label, access_policy, delivery_policy,
                    status, created_by, access_snapshot, granted_by_user_id, granted_at,
                    external_conversation_kind, observed_member_count, metadata, principal_id)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, 'active', $11, $12, $13, $14, $15, $16, $17, $18)
               RETURNING {}"#,
            binding_columns_for_returning()
        );
        let binding: ChannelBinding = sqlx::query_as::<_, BindingDb>(&query)
            .bind(Uuid::new_v4())
            .bind(write.company_id)
            .bind(write.target.desk_id())
            .bind(write.installation_id.map(Into::<Uuid>::into))
            .bind(write.transport.as_str())
            .bind(write.namespace.as_str())
            .bind(write.external_endpoint_key.as_str())
            .bind(&write.display_label)
            .bind(write.access_policy.as_str())
            .bind(write.delivery_policy.as_str())
            .bind(&created_by)
            .bind(&access_snapshot)
            .bind(granted_by_user_id)
            .bind(granted_at)
            .bind(external_conversation_kind)
            .bind(observed_member_count)
            .bind(&write.metadata)
            .bind(write.target.principal_id().map(|id| id.as_uuid()))
            .fetch_one(&mut *transaction)
            .await
            .map_err(endpoint_conflict_error)?
            .try_into()?;

        append_audit_event(
            &mut transaction,
            &binding,
            BindingAuditAction::Linked,
            None,
            &write.created_by,
        )
        .await?;
        transaction.commit().await.map_err(AppError::from)?;
        Ok(binding)
    }

    async fn active_bindings_for_target(
        &self,
        company_id: Uuid,
        target: crate::entities::address::AddressTarget,
    ) -> AppResult<Vec<ChannelBinding>> {
        let query = format!(
            "{} AND binding.company_id = $1 AND binding.channel_id IS NOT DISTINCT FROM $2 \
             AND binding.principal_id IS NOT DISTINCT FROM $3 \
             ORDER BY binding.transport, binding.created_at, binding.id",
            active_binding_select()
        );
        sqlx::query_as::<_, BindingDb>(&query)
            .bind(company_id)
            .bind(target.desk_id())
            .bind(target.principal_id().map(|id| id.as_uuid()))
            .fetch_all(&self.pool)
            .await
            .map_err(AppError::from)?
            .into_iter()
            .map(TryInto::try_into)
            .collect()
    }

    /// The exact endpoint lookup an inbound event routes through.
    ///
    /// `installation_id` participates as a value *and* as a NULL test, because SQL equality on a
    /// NULL matches nothing: an email endpoint would otherwise be unroutable, and — worse — a
    /// caller could omit the installation and have a Slack endpoint resolve against the deployment
    /// namespace.
    async fn find_active_binding_by_endpoint(
        &self,
        endpoint: &InboundEndpoint,
    ) -> AppResult<Option<ChannelBinding>> {
        let query = format!(
            "{} AND binding.transport = $1 \
               AND binding.namespace = $2 \
               AND binding.external_endpoint_key = $3 \
               AND binding.installation_id IS NOT DISTINCT FROM $4",
            active_binding_select()
        );
        sqlx::query_as::<_, BindingDb>(&query)
            .bind(endpoint.transport.as_str())
            .bind(endpoint.namespace.as_str())
            .bind(endpoint.external_endpoint_key.as_str())
            .bind(endpoint.installation_id.map(Into::<Uuid>::into))
            .fetch_optional(&self.pool)
            .await
            .map_err(AppError::from)?
            .map(TryInto::try_into)
            .transpose()
    }

    async fn list_bindings_for_company(&self, company_id: Uuid) -> AppResult<Vec<ChannelBinding>> {
        let query = format!(
            "{} WHERE binding.company_id = $1 \
             ORDER BY binding.created_at DESC, binding.id DESC",
            binding_select()
        );
        sqlx::query_as::<_, BindingDb>(&query)
            .bind(company_id)
            .fetch_all(&self.pool)
            .await
            .map_err(AppError::from)?
            .into_iter()
            .map(TryInto::try_into)
            .collect()
    }

    async fn get_binding(
        &self,
        company_id: Uuid,
        binding_id: ChannelBindingId,
    ) -> AppResult<Option<ChannelBinding>> {
        let query = format!(
            "{} WHERE binding.company_id = $1 AND binding.id = $2",
            binding_select()
        );
        sqlx::query_as::<_, BindingDb>(&query)
            .bind(company_id)
            .bind(binding_id.as_uuid())
            .fetch_optional(&self.pool)
            .await
            .map_err(AppError::from)?
            .map(TryInto::try_into)
            .transpose()
    }

    async fn set_binding_status(&self, change: BindingStatusChange) -> AppResult<ChannelBinding> {
        change.validate()?;
        let action = change.audit_action();
        let mut transaction = self.pool.begin().await.map_err(AppError::from)?;

        sqlx::query("SET LOCAL lock_timeout='5s'")
            .execute(&mut *transaction)
            .await?;
        // Pin the tenant before child rows, matching the parent locks an audit insert needs.
        sqlx::query("SELECT id FROM companies WHERE id=$1 FOR KEY SHARE")
            .bind(change.company_id)
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or_else(|| AppError::NotFound("That company was not found.".into()))?;
        let principal: Option<Option<Uuid>> = sqlx::query_scalar(
            "SELECT principal_id FROM channel_bindings WHERE company_id=$1 AND id=$2",
        )
        .bind(change.company_id)
        .bind(change.binding_id.as_uuid())
        .fetch_optional(&mut *transaction)
        .await?;
        if let Some(principal) = principal
            .ok_or_else(|| AppError::NotFound("That channel binding was not found.".into()))?
        {
            sqlx::query("SELECT id FROM principals WHERE company_id=$1 AND id=$2 FOR UPDATE")
                .bind(change.company_id)
                .bind(principal)
                .fetch_optional(&mut *transaction)
                .await?
                .ok_or_else(|| AppError::NotFound("That principal was not found.".into()))?;
        }
        let previous: ChannelBinding = sqlx::query_as::<_, BindingDb>(&format!(
            "SELECT {} FROM channel_bindings AS binding WHERE binding.company_id=$1 AND binding.id=$2 FOR UPDATE",
            binding_columns_for_returning()))
            .bind(change.company_id).bind(change.binding_id.as_uuid()).fetch_optional(&mut *transaction).await?
            .ok_or_else(|| AppError::NotFound("That channel binding was not found.".into()))?.try_into()?;
        if previous.status == change.status && previous.disabled_reason == change.reason {
            transaction.commit().await?;
            return Ok(previous);
        }
        // Re-activating configures the desk; pausing, disabling and unlinking stop work and stay
        // allowed on an archived unit (Plan08 02B.4).
        if change.status.is_active()
            && let Some(desk) = previous.target.desk_id()
        {
            crate::adapters::persistence::department::require_active_desk_on(
                &mut transaction,
                crate::domain::workflow::CompanyId::new(change.company_id),
                desk,
            )
            .await?;
        }

        let query = format!(
            r#"UPDATE channel_bindings AS binding
               SET status = $3,
                   disabled_reason = $4,
                   updated_at = CURRENT_TIMESTAMP
               WHERE binding.company_id = $1 AND binding.id = $2
               RETURNING {}"#,
            binding_columns_for_returning()
        );
        let binding: ChannelBinding = sqlx::query_as::<_, BindingDb>(&query)
            .bind(change.company_id)
            .bind(change.binding_id.as_uuid())
            .bind(change.status.as_str())
            .bind(stored_reason(change.reason))
            .fetch_optional(&mut *transaction)
            .await
            .map_err(endpoint_conflict_error)?
            .ok_or_else(|| AppError::NotFound("That channel binding was not found.".into()))?
            .try_into()?;

        append_audit_event(
            &mut transaction,
            &binding,
            action,
            change.reason,
            &change.actor,
        )
        .await?;
        transaction.commit().await.map_err(AppError::from)?;
        Ok(binding)
    }

    async fn list_binding_audit_events(
        &self,
        company_id: Uuid,
        binding_id: ChannelBindingId,
        limit: i64,
    ) -> AppResult<Vec<BindingAuditEvent>> {
        let limit = limit.clamp(1, MAX_BINDING_AUDIT_EVENTS);
        let query = format!(
            r#"SELECT {}
               FROM binding_audit_events AS event
               WHERE event.company_id = $1 AND event.binding_id = $2
               ORDER BY event.created_at DESC, event.id DESC
               LIMIT $3"#,
            super::AUDIT_EVENT_COLUMNS
        );
        sqlx::query_as::<_, AuditEventDb>(&query)
            .bind(company_id)
            .bind(binding_id.as_uuid())
            .bind(limit)
            .fetch_all(&self.pool)
            .await
            .map_err(AppError::from)?
            .into_iter()
            .map(TryInto::try_into)
            .collect()
    }
}

/// Append one lifecycle record, built from the binding as it now stands.
///
/// The metadata comes from [`ChannelBinding::audit_metadata`] rather than from the caller, so no
/// call site can decide to put something else in it.
pub(super) async fn append_audit_event(
    transaction: &mut sqlx::PgConnection,
    binding: &ChannelBinding,
    action: BindingAuditAction,
    reason: Option<BindingChangeReason>,
    actor: &CreationProvenance,
) -> AppResult<()> {
    let metadata = serde_json::to_value(binding.audit_metadata())
        .map_err(|error| AppError::Internal(error.to_string()))?;
    // A person's write records the role with which they manage the binding's owner: the desk's
    // department, or the agent (Plan06 02B). System writes and person addresses record none.
    let person = match actor.actor_type {
        crate::entities::creation::CreatorType::User => actor.actor_id,
        crate::entities::creation::CreatorType::System => None,
    };
    sqlx::query(
        r#"INSERT INTO binding_audit_events
               (id, company_id, binding_id, action, reason, actor, metadata, acting_role)
           VALUES ($1, $2, $3, $4, $5, $6, $7, CASE
               WHEN $8::uuid IS NULL THEN NULL
               WHEN $9::uuid IS NOT NULL THEN (SELECT unit_management_role($8, $2, desk.department_id)
                   FROM channels AS desk WHERE desk.company_id = $2 AND desk.id = $9)
               ELSE (SELECT agent_management_role($8, $2, agent.agent_id)
                   FROM principals AS agent
                   WHERE agent.company_id = $2 AND agent.id = $10 AND agent.kind = 'agent')
           END)"#,
    )
    .bind(Uuid::new_v4())
    .bind(binding.company_id)
    .bind(binding.id.as_uuid())
    .bind(action.as_str())
    .bind(stored_reason(reason))
    .bind(encoded_provenance(actor)?)
    .bind(metadata)
    .bind(person)
    .bind(binding.target.desk_id())
    .bind(binding.target.principal_id().map(|principal| principal.as_uuid()))
    .execute(&mut *transaction)
    .await
    .map_err(AppError::from)?;
    Ok(())
}

/// Two channels claiming one conversation is contention, not a fault, so it reads back as a
/// conflict a manager can act on.
fn endpoint_conflict_error(error: sqlx::Error) -> AppError {
    if error
        .as_database_error()
        .and_then(|database_error| database_error.code())
        .as_deref()
        == Some(UNIQUE_VIOLATION)
    {
        return AppError::Conflict(
            "That endpoint is already linked to another channel. Disable the existing binding \
             first."
                .into(),
        );
    }
    AppError::from(error)
}

/// `RETURNING` has no `FROM` to alias, so the shared column list loses its qualifier here.
fn binding_columns_for_returning() -> String {
    super::BINDING_COLUMNS.replace("binding.", "")
}
