//! Company-wide ownership of one managed native publication across workflow invocations.
use super::*;
use crate::application::agent::{ActionEffect, ToolCallOrigin};
use crate::application::workflow::actions::{ActionRequest, ActionScope, ProviderIdempotencyKey};
use crate::application::workflow::meta_publication::{self, Attempt, ManagedAttempt};
use crate::entities::mcp::McpAuth;
use serde_json::Value;

#[derive(sqlx::FromRow)]
struct Owner {
    run_id: Uuid,
    invocation_id: Uuid,
    argument_digest: String,
    marker_id: Uuid,
    entry_id: Uuid,
    intent_digest: String,
    connection_id: Uuid,
    connection_revision: i64,
    credential_revision: i64,
    actor_id: Uuid,
    state: String,
    store_id: Uuid,
}

async fn owner_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActionScope,
    variant: Uuid,
) -> AppResult<Option<Owner>> {
    Ok(sqlx::query_as(
        "SELECT run_id,invocation_id,argument_digest,marker_id,entry_id,intent_digest,connection_id,
                connection_revision,credential_revision,actor_id,state,store_id
         FROM workflow_meta_publication_entries WHERE (company_id,variant_id)=($1,$2) FOR UPDATE",
    )
    .bind(scope.company.as_uuid())
    .bind(variant)
    .fetch_optional(&mut **tx)
    .await?)
}

pub(super) enum PublicationClaim {
    Ungoverned,
    Claimed(ManagedAttempt),
    Unavailable,
}

pub(super) fn candidate(action: &crate::application::workflow::actions::FrozenAction) -> bool {
    let original = action.request();
    original.operation_key.as_str() == meta_publication::FILE
        && original.contract.policy.effect == ActionEffect::Write
}

pub(super) async fn claim_on(
    tx: &mut Transaction<'_, Postgres>,
    action: &crate::application::workflow::actions::FrozenAction,
    subject: &crate::application::workflow::actions::ApprovalSubject,
    marker: Uuid,
    entry: Uuid,
    provider: Option<&ProviderIdempotencyKey>,
) -> AppResult<PublicationClaim> {
    if !candidate(action) {
        return Ok(PublicationClaim::Ungoverned);
    }
    let original = action.request();
    let Ok(connection_id) = super::mcp::mcp_target(&original.target) else {
        return Ok(PublicationClaim::Ungoverned);
    };
    let connection = super::mcp::connection_on(tx, original.scope.company, connection_id)
        .await?
        .ok_or_else(missing)?;
    if !url::Url::parse(connection.endpoint.as_str())
        .is_ok_and(|endpoint| endpoint.path() == "/mcp/marketing" && endpoint.query().is_none())
    {
        return Ok(PublicationClaim::Ungoverned);
    }
    if connection.auth != McpAuth::Bearer
        || !matches!(original.context.origin, ToolCallOrigin::Workflow)
    {
        return Err(missing());
    }
    if !provider.is_some_and(|key| meta_publication::is_provider_key(key.as_str())) {
        return Err(missing());
    }
    let variant = meta_publication::scoped_variant(
        &original.arguments,
        original.idempotency.as_ref().map(|key| key.as_str()),
    )?;
    let store = meta_publication::expected_store(&original.arguments)?;
    let attempt = meta_publication::attempt(entry, &original.arguments)?;
    let scope = original.scope;
    let inserted = sqlx::query(
        "INSERT INTO workflow_meta_publication_entries
          (company_id,variant_id,run_id,invocation_id,argument_digest,marker_id,entry_id,intent_digest,
           connection_id,connection_revision,credential_revision,actor_id,state,store_id)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,'possible',$13) ON CONFLICT DO NOTHING",
    )
    .bind(scope.company.as_uuid())
    .bind(variant)
    .bind(scope.run.as_uuid())
    .bind(subject.invocation.as_uuid())
    .bind(subject.argument_digest.as_str())
    .bind(marker)
    .bind(entry)
    .bind(&attempt.digest)
    .bind(connection.id)
    .bind(connection.revision)
    .bind(connection.credential_revision)
    .bind(original.context.actor)
    .bind(store)
    .execute(&mut **tx)
    .await?
    .rows_affected() == 1;
    if inserted {
        return Ok(PublicationClaim::Claimed(ManagedAttempt {
            attempt,
            predecessor: None,
        }));
    }
    let owner = owner_on(tx, scope, variant).await?.ok_or_else(missing)?;
    if owner.store_id != store
        || owner.connection_id != connection.id
        || owner.actor_id != original.context.actor
        || owner.connection_revision != connection.revision
        || owner.credential_revision != connection.credential_revision
        || owner.state != "deferred"
    {
        return Ok(PublicationClaim::Unavailable);
    }
    sqlx::query(
        "UPDATE workflow_meta_publication_entries SET run_id=$3,invocation_id=$4,argument_digest=$5,
           marker_id=$6,entry_id=$7,intent_digest=$8,state='possible'
         WHERE (company_id,variant_id)=($1,$2)",
    )
    .bind(scope.company.as_uuid())
    .bind(variant)
    .bind(scope.run.as_uuid())
    .bind(subject.invocation.as_uuid())
    .bind(subject.argument_digest.as_str())
    .bind(marker)
    .bind(entry)
    .bind(&attempt.digest)
    .execute(&mut **tx)
    .await?;
    Ok(PublicationClaim::Claimed(ManagedAttempt {
        attempt,
        predecessor: Some(Attempt {
            entry: owner.entry_id,
            digest: owner.intent_digest,
        }),
    }))
}

pub(super) async fn exact_on(
    tx: &mut Transaction<'_, Postgres>,
    action: &ActionRequest,
    subject: &crate::application::workflow::actions::ApprovalSubject,
    marker: Uuid,
    entry: Uuid,
    provider_key: Option<&str>,
) -> AppResult<(Uuid, Attempt)> {
    if !provider_key.is_some_and(meta_publication::is_provider_key) {
        return Err(missing());
    }
    let variant = meta_publication::scoped_variant(
        &action.arguments,
        action.idempotency.as_ref().map(|key| key.as_str()),
    )?;
    let attempt = meta_publication::attempt(entry, &action.arguments)?;
    let owner = owner_on(tx, action.scope, variant)
        .await?
        .ok_or_else(missing)?;
    if owner.store_id != meta_publication::expected_store(&action.arguments)?
        || owner.run_id != action.scope.run.as_uuid()
        || owner.invocation_id != subject.invocation.as_uuid()
        || owner.argument_digest != subject.argument_digest.as_str()
        || owner.marker_id != marker
        || owner.entry_id != entry
        || owner.intent_digest != attempt.digest
        || owner.state != "possible"
        || owner.actor_id != action.context.actor
        || super::mcp::mcp_target(&action.target)? != owner.connection_id
    {
        return Err(conflict());
    }
    Ok((variant, attempt))
}

pub(super) async fn record_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActionScope,
    variant: Uuid,
    attempt: &Attempt,
    provider_key: &str,
    result: &Value,
) -> AppResult<()> {
    let owner = owner_on(tx, scope, variant).await?.ok_or_else(missing)?;
    let state = meta_publication::verify(owner.store_id, variant, attempt, provider_key, result)?;
    let updated = sqlx::query(
        "UPDATE workflow_meta_publication_entries SET state=$4
         WHERE (company_id,variant_id,entry_id)=($1,$2,$3) AND state='possible'",
    )
    .bind(scope.company.as_uuid())
    .bind(variant)
    .bind(attempt.entry)
    .bind(state)
    .execute(&mut **tx)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(conflict());
    }
    Ok(())
}

pub(super) async fn operator_exact_on(
    tx: &mut Transaction<'_, Postgres>,
    action: &ActionRequest,
    subject: &crate::application::workflow::actions::ApprovalSubject,
    marker: Uuid,
    entry: Uuid,
    provider_key: Option<&str>,
) -> AppResult<(Uuid, Attempt)> {
    let id = super::mcp::mcp_target(&action.target)?;
    let connection = super::mcp::connection_on(tx, action.scope.company, id)
        .await?
        .ok_or_else(missing)?;
    let (variant, attempt) = exact_on(tx, action, subject, marker, entry, provider_key).await?;
    let unchanged: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM workflow_meta_publication_entries
         WHERE (company_id,variant_id,connection_id,connection_revision,credential_revision)=($1,$2,$3,$4,$5))",
    )
    .bind(action.scope.company.as_uuid())
    .bind(variant)
    .bind(id)
    .bind(connection.revision)
    .bind(connection.credential_revision)
    .fetch_one(&mut **tx)
    .await?;
    if !unchanged {
        return Err(missing());
    }
    Ok((variant, attempt))
}
