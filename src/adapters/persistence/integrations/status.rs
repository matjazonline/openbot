//! Safe metadata for one configured binding, never the rest of its owner's vault.
use super::*;
use crate::application::integrations::choices::BindingStatusRequest;
impl PostgresVault {
    pub(crate) async fn binding_status(
        &self,
        request: BindingStatusRequest<'_>,
    ) -> IntegrationResult<Option<AccountUseStatus>> {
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
        let grant = match super::grants::grant_on(&mut tx, request.reference.grant).await {
            Ok(grant) => grant,
            Err(IntegrationError::NotFound) => return Ok(None),
            Err(error) => return Err(error),
        };
        if grant.account != request.reference.account
            || &grant.client != request.client
            || &grant.host_scope != request.scope
            || &grant.binding != request.binding
        {
            return Err(IntegrationError::Denied);
        }
        let account =
            match super::grants::read_account_on(&mut tx, &grant.owner, grant.account).await {
                Ok(account) => account,
                Err(IntegrationError::NotFound) => return Ok(None),
                Err(error) => return Err(error),
            };
        let grant = super::grants::grant_on(&mut tx, grant.id).await?;
        if grant.account != request.reference.account
            || &grant.client != request.client
            || &grant.host_scope != request.scope
            || &grant.binding != request.binding
        {
            return Err(IntegrationError::Denied);
        }
        let policy_current = match self.registry.policy(&grant.app) {
            Ok(policy) => policy == grant.app_policy,
            Err(IntegrationError::NotFound) => false,
            Err(error) => return Err(error),
        };
        let screening_current = self
            .screening_acceptance_current(&mut tx, account.id, &grant.app)
            .await?;
        let result = AccountUseStatus {
            account: account.id,
            app: grant.app,
            label: account.metadata.label().to_owned(),
            status: account.status,
            authorization_current: policy_current
                && screening_current
                && request.reference.authorization == account.authorization_revision
                && grant.account_authorization == account.authorization_revision
                && request.reference.grant_revision == grant.revision,
            grant_enabled: grant.enabled,
        };
        tx.rollback().await.map_err(storage_error)?;
        Ok(Some(result))
    }
}

impl PostgresVault {
    pub(crate) async fn lock_google_selection_on(
        db: &mut sqlx::PgConnection,
        snapshot: &crate::domain::integrations::authority::AuthorizationSnapshot,
    ) -> IntegrationResult<()> {
        let account: Option<uuid::Uuid> = sqlx::query_scalar(
            "SELECT id FROM integration_accounts WHERE id=$1 AND authorization_revision=$2
             AND status='ready' AND screening_acceptance=$3 FOR SHARE",
        )
        .bind(snapshot.account.as_uuid())
        .bind(snapshot.account_authorization.get())
        .bind(crate::application::integrations::screening::disclosure_digest())
        .fetch_optional(&mut *db)
        .await
        .map_err(storage_error)?;
        let grant: Option<uuid::Uuid> = sqlx::query_scalar(
            "SELECT id FROM integration_use_grants WHERE id=$1 AND account_id=$2 AND revision=$3
             AND account_authorization=$4 AND app_policy=$5 AND destination=$6 AND enabled FOR SHARE",
        ).bind(snapshot.grant.as_uuid()).bind(snapshot.account.as_uuid()).bind(snapshot.grant_revision.get())
            .bind(snapshot.account_authorization.get()).bind(snapshot.app_policy.as_str()).bind(snapshot.destination.as_str())
            .fetch_optional(db).await.map_err(storage_error)?;
        if account.is_none() || grant.is_none() {
            return Err(IntegrationError::Denied);
        }
        Ok(())
    }

    pub(crate) async fn google_mailbox_label_on(
        db: &mut sqlx::PgConnection,
        snapshot: &crate::domain::integrations::authority::AuthorizationSnapshot,
    ) -> IntegrationResult<String> {
        let label: String = sqlx::query_scalar(
            "SELECT account.metadata::jsonb->>'label' FROM integration_accounts AS account
             WHERE account.id=$1 AND account.authorization_revision=$2 AND account.status='ready'",
        )
        .bind(snapshot.account.as_uuid())
        .bind(snapshot.account_authorization.get())
        .fetch_optional(db)
        .await
        .map_err(storage_error)?
        .ok_or(IntegrationError::Denied)?;
        crate::application::integrations::screening::inspect(&serde_json::Value::String(
            label.clone(),
        ))?;
        Ok(label)
    }

    pub(crate) async fn calendar_subject_on(
        db: &mut sqlx::PgConnection,
        snapshot: &crate::domain::integrations::authority::AuthorizationSnapshot,
    ) -> IntegrationResult<crate::domain::integrations::ExternalSubject> {
        let subject: String = sqlx::query_scalar(
            "SELECT external_identity::jsonb->>'subject' FROM integration_accounts
             WHERE id=$1 AND authorization_revision=$2 AND auth_config_id=$3 AND status='ready'",
        )
        .bind(snapshot.account.as_uuid())
        .bind(snapshot.account_authorization.get())
        .bind(snapshot.app.as_str())
        .fetch_optional(db)
        .await
        .map_err(storage_error)?
        .ok_or(IntegrationError::Denied)?;
        crate::application::integrations::screening::inspect(&serde_json::json!(subject))?;
        crate::domain::integrations::ExternalSubject::parse(subject)
    }

    pub(crate) async fn google_account_current_on(
        db: &mut sqlx::PgConnection,
        snapshot: &crate::domain::integrations::authority::AuthorizationSnapshot,
    ) -> IntegrationResult<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM integration_accounts
             WHERE id=$1 AND authorization_revision=$2 AND status='ready' AND screening_acceptance=$3)",
        )
        .bind(snapshot.account.as_uuid())
        .bind(snapshot.account_authorization.get())
        .bind(crate::application::integrations::screening::disclosure_digest())
        .fetch_one(db)
        .await
        .map_err(storage_error)
    }
}
