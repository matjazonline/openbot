//! Entry-scoped credential transactions. SQLx and plaintext never leave this adapter.
mod commit;
mod locked;
mod subject;
use subject::CredentialUse;
mod rotating;
mod write;
use super::{PostgresVault, accounts};
use crate::{
    adapters::persistence::credentials::envelope::CredentialContext,
    application::integrations::{AuthorizedInvocation, ExecutionContext, renewal::*},
    domain::integrations::*,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use commit::Observation;
use locked::{Locked, PendingRenewal};
use secrecy::SecretString;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;
type Tx = Transaction<'static, Postgres>;
fn db_error(error: sqlx::Error) -> ResolutionError {
    match error.as_database_error().and_then(|e| e.code()).as_deref() {
        Some("55P03") => {
            super::observations::Event::LockTimeout.emit();
            ResolutionError::Retry(RetryReason::LockBusy, None)
        }
        Some("57014") => ResolutionError::Retry(RetryReason::LockBusy, None),
        _ => super::storage_error(error).into(),
    }
}
fn provider(
    vault: &PostgresVault,
    app: &AppId,
) -> ResolutionResult<std::sync::Arc<dyn RenewalProvider>> {
    match &vault.registry.get(app)?.renewal {
        RenewalStrategy::ReusableRefresh(p) | RenewalStrategy::StrictRotating(p) => Ok(p.clone()),
        RenewalStrategy::NoRenewal => Err(IntegrationError::Unavailable.into()),
    }
}
pub(super) struct ResolvedPayload {
    pub injection: crate::application::integrations::private::TypedInjection,
    pub generation: CredentialGeneration,
    pub expires_at: Option<DateTime<Utc>>,
    pub session_policy: SessionPolicy,
}

fn resolved(
    vault: &PostgresVault,
    s: &Locked,
    payload: &SecretString,
    generation: CredentialGeneration,
    expires_at: Option<DateTime<Utc>>,
) -> ResolutionResult<ResolvedPayload> {
    use crate::application::integrations::private::InjectionMethod;
    use crate::domain::integrations::authority::InvocationKind;
    use secrecy::ExposeSecret;
    let entry = vault.registry.get(&s.app)?;
    let injection = entry.adapter.injection(payload)?;
    let max = match s.purpose {
        InvocationKind::DeterministicHttp => crate::application::workflow::http::MAX_HTTP_SECRET,
        InvocationKind::DeterministicMcp if matches!(injection.method, InjectionMethod::Bearer) => {
            crate::domain::entities::mcp::MAX_MCP_SECRET_BYTES
        }
        _ => return Err(IntegrationError::Denied.into()),
    };
    if injection.value.expose_secret().len() > max {
        return Err(IntegrationError::Credential.into());
    }
    let session_policy = entry.renewal.session_policy();
    Ok(ResolvedPayload {
        injection,
        generation,
        expires_at,
        session_policy,
    })
}
async fn under_lock(
    vault: &PostgresVault,
    i: &CredentialUse<'_>,
    work: &RenewalWork,
) -> ResolutionResult<ResolvedPayload> {
    let mut s = locked::lock(vault, i, work).await?;
    let entry = vault.registry.get(&s.app)?;
    if let Some(pending) = &s.pending {
        if !matches!(entry.renewal, RenewalStrategy::StrictRotating(_)) {
            return Err(IntegrationError::Credential.into());
        }
        let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(&mut *s.tx)
            .await
            .map_err(db_error)?;
        if now >= pending.deadline {
            return write::reconnect(vault, s, work).await;
        }
        return Err(ResolutionError::Retry(
            RetryReason::Pending,
            Some(pending.deadline),
        ));
    }
    let provider = match &entry.renewal {
        RenewalStrategy::NoRenewal => {
            // A token that expires but cannot be renewed (GitHub App user tokens) is never
            // handed out once expired: the account says it needs a reconnect (finding 02 #1).
            if entry.adapter.expired(&s.payload, Utc::now())? {
                return write::reconnect(vault, s, work).await;
            }
            let result = resolved(vault, &s, &s.payload, s.versions.generation, None)?;
            s.tx.rollback().await.map_err(db_error)?;
            super::observations::Event::CacheHit.emit();
            return Ok(result);
        }
        RenewalStrategy::ReusableRefresh(p) | RenewalStrategy::StrictRotating(p) => p.clone(),
    };
    match provider.assess(&s.payload, s.versions.generation, Utc::now())? {
        RenewalDecision::Cached { expires_at } => {
            let result = resolved(
                vault,
                &s,
                &s.payload,
                s.versions.generation,
                Some(expires_at),
            )?;
            s.tx.rollback().await.map_err(db_error)?;
            super::observations::Event::CacheHit.emit();
            Ok(result)
        }
        RenewalDecision::Cooldown(at) => {
            Err(ResolutionError::Retry(RetryReason::Cooldown, Some(at)))
        }
        RenewalDecision::Request => match &entry.renewal {
            RenewalStrategy::StrictRotating(_) => {
                let pending = rotating::reserve(vault, s, work).await?;
                rotating::execute(vault, &pending, i, work).await
            }
            _ => write::request(vault, s, i, work).await,
        },
    }
}
#[async_trait]
impl CredentialResolver for PostgresVault {
    async fn resolve(
        &self,
        i: &AuthorizedInvocation,
        context: &ExecutionContext,
    ) -> ResolutionResult<ResolvedCredential> {
        Box::pin(self.resolve_credential(&CredentialUse::business(i, context))).await
    }
}
impl PostgresVault {
    pub(crate) async fn resolve_configuration_credential(
        &self,
        context: &crate::application::integrations::OwnerDiscoveryContext,
    ) -> ResolutionResult<ResolvedCredential> {
        Box::pin(self.resolve_credential(&CredentialUse::configuration(context))).await
    }
    pub(crate) async fn resolve_owner_sheets_credential_inner(
        &self,
        owner: &crate::application::integrations::VerifiedOwner,
        account: AccountId,
        expected: AuthorizationRevision,
        work: &crate::application::integrations::ConnectWork,
    ) -> ResolutionResult<crate::application::integrations::private::ResolvedOwnerCredential> {
        let resolved = Box::pin(
            self.resolve_payload(&CredentialUse::owner_sheets(owner, account, expected, work)),
        )
        .await?;
        Ok(
            crate::application::integrations::private::ResolvedOwnerCredential {
                injection: resolved.injection,
                generation: resolved.generation,
            },
        )
    }
    pub(crate) async fn record_calendar_owner_drift(
        &self,
        invocation: &AuthorizedInvocation,
        context: &ExecutionContext,
        generation: CredentialGeneration,
    ) -> IntegrationResult<()> {
        use crate::application::integrations::manifests::CALENDAR_MCP_ENDPOINT;
        if invocation.authorization.destination.as_str() != CALENDAR_MCP_ENDPOINT {
            return Err(IntegrationError::Denied);
        }
        let i = CredentialUse::business(invocation, context);
        let work = RenewalWork {
            deadline: i.deadline.min(Utc::now() + chrono::Duration::seconds(5)),
            cancellation: i.cancellation().clone(),
        };
        let remaining = (work.deadline - Utc::now())
            .to_std()
            .map_err(|_| IntegrationError::Denied)?;
        tokio::select! { biased;
            _ = work.cancellation.cancelled() => Err(IntegrationError::Denied),
            _ = tokio::time::sleep(remaining) => Err(IntegrationError::Unavailable),
            result = async {
                i.check(self).await?;
                let mut locked = locked::lock(self, &i, &work).await.map_err(|_| IntegrationError::Denied)?;
                if locked.versions.generation != generation {
                    return Err(IntegrationError::Conflict);
                }
                locked::live(&mut locked.tx, &i, &work).await.map_err(|_| IntegrationError::Denied)?;
                match write::reconnect(self, locked, &work).await {
                    Err(ResolutionError::ReconnectRequired) => Ok(()),
                    _ => Err(IntegrationError::Denied),
                }
            } => result,
        }
    }

    async fn resolve_credential(
        &self,
        i: &CredentialUse<'_>,
    ) -> ResolutionResult<ResolvedCredential> {
        let authorization = i.authorization().ok_or(IntegrationError::Denied)?.clone();
        let resolved = Box::pin(self.resolve_payload(i)).await?;
        Ok(ResolvedCredential {
            injection: resolved.injection,
            authorization,
            generation: resolved.generation,
            expires_at: resolved.expires_at,
            session_policy: resolved.session_policy,
        })
    }

    async fn resolve_payload(&self, i: &CredentialUse<'_>) -> ResolutionResult<ResolvedPayload> {
        let deadline = i.deadline.min(Utc::now() + chrono::Duration::seconds(30));
        let remaining = (deadline - Utc::now())
            .to_std()
            .map_err(|_| IntegrationError::Denied)?;
        let cancellation = i.cancellation();
        let work = RenewalWork {
            deadline,
            cancellation: cancellation.clone(),
        };
        let result = tokio::select! { biased;
            _=cancellation.cancelled()=>Err(ResolutionError::Cancelled),
            _=tokio::time::sleep(remaining)=>Err(ResolutionError::Retry(RetryReason::Unavailable,None)),
            result=async {
                let _single_flight = self
                    .renewal_locks
                    .acquire(i.account(), cancellation)
                    .await
                    .ok_or(ResolutionError::Cancelled)?;
                i.check(self).await?;
                let resolved=Box::pin(under_lock(self,i,&work)).await?;
                i.check(self).await?;
                if resolved.expires_at.is_some_and(|e|e<Utc::now()+chrono::Duration::seconds(60)) {
                    return Err(ResolutionError::Retry(RetryReason::TokenMargin,None));
                }
                Ok(resolved)
            }=>result,
        };
        if let Err(error) = result {
            super::observations::Event::ResolutionFailed(error).emit();
        }
        result
    }
}

#[cfg(test)]
#[path = "../renewal_tests/protocol.rs"]
pub(crate) mod testsupport;
