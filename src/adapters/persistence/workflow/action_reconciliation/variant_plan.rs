//! Exact native reservation and publication receipts use the frozen connection.
use super::{super::mcp, *};
use crate::{
    adapters::persistence::credentials::envelope::CredentialContext,
    application::{
        agent::{ActionEffect, ToolCallOrigin},
        services::mcp_client::{
            McpPreparation, McpPreparationFailure, McpPreparationResult, McpRequestAuthority,
            McpSessionBudget,
        },
        use_cases::mcp::ReviewDiscoveryPin,
        workflow::{
            mcp::{ReviewSessionAdmission, ReviewSessionIdentity, discovery_matches},
            meta_lineage, meta_publication,
        },
    },
    domain::workflow::{
        EvidenceProviderId, EvidenceRecordReference, EvidenceVerifierId, EvidenceVerifierVersion,
    },
    entities::mcp::{McpAuth, McpEndpoint, McpToolName},
};
use secrecy::SecretString;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const REGISTRATION: &str = "bizi44-meta-variant-plan-v1";
pub(super) const PUBLICATION_REGISTRATION: &str = "bizi44-meta-publication-v1";

pub(super) fn registered_native_receipt(command: &ReconcileActionCommand) -> bool {
    matches!(
        &command.input,
        EvidenceInput::VerifiedReference { registration, .. }
            if matches!(registration.as_str(), REGISTRATION | PUBLICATION_REGISTRATION)
    )
}

pub(super) async fn accept_publication_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &ReconcileActionCommand,
    snapshot: &ReconciliationSnapshot,
    evidence: &VerifiedEvidence,
) -> AppResult<()> {
    let EvidenceInput::VerifiedReference { registration, .. } = &command.input else {
        return Ok(());
    };
    if registration.as_str() != PUBLICATION_REGISTRATION {
        return Ok(());
    }
    let receipt = evidence.recovered_result().ok_or_else(missing)?;
    let [entry] = snapshot.entries.as_slice() else {
        return Err(missing());
    };
    let original = snapshot.action.request();
    let provider_key: Option<String> = sqlx::query_scalar(
        "SELECT provider_key FROM workflow_action_dispatches
         WHERE (company_id,run_id,execution_id,invocation_id,argument_digest,id)=($1,$2,$3,$4,$5,$6)
            AND effect_kind='remote'",
    )
    .bind(command.scope.company.as_uuid())
    .bind(command.scope.run.as_uuid())
    .bind(command.scope.execution.as_uuid())
    .bind(snapshot.subject.invocation.as_uuid())
    .bind(snapshot.subject.argument_digest.as_str())
    .bind(snapshot.marker.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    let provider_key = provider_key.as_deref().ok_or_else(missing)?;
    let (variant, attempt) = super::super::meta_publication_entry::operator_exact_on(
        tx,
        original,
        &snapshot.subject,
        snapshot.marker.as_uuid(),
        entry.id.as_uuid(),
        Some(provider_key),
    )
    .await?;
    super::super::meta_publication_entry::record_on(
        tx,
        command.scope,
        variant,
        &attempt,
        provider_key,
        receipt,
    )
    .await
}

#[derive(Clone, Copy)]
enum Kind {
    VariantPlan,
    Publication,
}

pub(super) fn registered(
    persistence: &PostgresPersistence,
    command: &ReconcileActionCommand,
    snapshot: &ReconciliationSnapshot,
    id: &EvidenceVerifierId,
) -> AppResult<Option<Arc<dyn ActionEvidenceVerifier>>> {
    let action = snapshot.action.request();
    let kind = match id.as_str() {
        REGISTRATION
            if meta_lineage::supports(action.operation_key.as_str(), &action.arguments) =>
        {
            Kind::VariantPlan
        }
        PUBLICATION_REGISTRATION if action.operation_key.as_str() == meta_publication::FILE => {
            Kind::Publication
        }
        _ => return Ok(None),
    };
    if command.target != ReconciliationTarget::Remote
        || snapshot.delivery.is_some()
        || snapshot.entries.len() != 1
        || action.contract.policy.effect != ActionEffect::Write
        || !matches!(action.context.origin, ToolCallOrigin::Workflow)
    {
        return Ok(None);
    }
    let registration = EvidenceVerifierRegistration::approve(
        id.clone(),
        EvidenceVerifierVersion::parse("v1").map_err(|_| missing())?,
        EvidenceProviderId::parse("bizi44-marketing").map_err(|_| missing())?,
        &action.contract,
        &action.target,
    )?;
    Ok(Some(Arc::new(Verifier {
        persistence: persistence.clone(),
        command: command.clone(),
        kind,
        registration,
    })))
}

struct Verifier {
    persistence: PostgresPersistence,
    command: ReconcileActionCommand,
    kind: Kind,
    registration: EvidenceVerifierRegistration,
}

struct Connection {
    endpoint: McpEndpoint,
    token: SecretString,
    pin: ReviewDiscoveryPin,
}

async fn current(
    persistence: &PostgresPersistence,
    lookup: &ActionRequest,
    actor: WorkflowActor,
) -> AppResult<Connection> {
    let company = lookup.scope.company;
    let ActionTarget::Connection { resource, .. } = lookup.target else {
        return Err(missing());
    };
    let mut tx = super::super::http::begin_http(persistence).await?;
    super::super::resources::authorize_use_on(&mut tx, company, actor, resource).await?;
    let (connection, access) = mcp::current_on(&mut tx, lookup).await?;
    let url = url::Url::parse(connection.endpoint.as_str()).map_err(|_| missing())?;
    if access != ActionAccessDecision::CurrentAccessConfirmed
        || connection.auth != McpAuth::Bearer
        || url.path() != "/mcp/marketing"
        || url.query().is_some()
        || super::super::integration_authority::mcp_snapshot(&mut tx, &connection)
            .await?
            .is_some()
    {
        return Err(missing());
    }
    let envelope: String = sqlx::query_scalar(
        "SELECT envelope FROM company_mcp_credentials WHERE (company_id,connection_id)=($1,$2)",
    )
    .bind(company.as_uuid())
    .bind(connection.id)
    .fetch_one(&mut *tx)
    .await?;
    let token = persistence.credential_cipher()?.open_envelope(
        &CredentialContext::company_mcp_credential(company.as_uuid(), connection.id),
        &envelope,
    )?;
    tx.commit().await?;
    Ok(Connection {
        endpoint: connection.endpoint,
        token,
        pin: ReviewDiscoveryPin {
            company: company.as_uuid(),
            connection: connection.id,
            revision: connection.revision,
            credential_revision: connection.credential_revision,
        },
    })
}

struct ReceiptAuthority {
    persistence: PostgresPersistence,
    lookup: ActionRequest,
    actor: WorkflowActor,
    identity: ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    lease: Uuid,
}

#[async_trait]
impl McpRequestAuthority for ReceiptAuthority {
    async fn check(&self) -> McpPreparationResult<()> {
        current(&self.persistence, &self.lookup, self.actor)
            .await
            .map_err(|_| McpPreparationFailure::Denied)?;
        let live = mcp::review_permits::discovery_live(
            &self.persistence,
            &self.identity,
            self.pin,
            self.lease,
        )
        .await
        .map_err(|_| McpPreparationFailure::Unavailable)?;
        if !live {
            return Err(McpPreparationFailure::Changed);
        }
        Ok(())
    }
}

impl Verifier {
    async fn lookup(
        &self,
        snapshot: &ReconciliationSnapshot,
        reference: &EvidenceRecordReference,
        cancellation: &CancellationToken,
    ) -> AppResult<Value> {
        let original = snapshot.action.request();
        let facts = super::receipt_run_facts(&self.persistence, &self.command, snapshot).await?;
        let provider_key: Option<String> = sqlx::query_scalar(
            "SELECT provider_key FROM workflow_action_dispatches
              WHERE (company_id,run_id,execution_id,invocation_id,argument_digest,id)=($1,$2,$3,$4,$5,$6)
                AND effect_kind='remote'",
        )
        .bind(original.scope.company.as_uuid())
        .bind(original.scope.run.as_uuid())
        .bind(original.scope.execution.as_uuid())
        .bind(snapshot.subject.invocation.as_uuid())
        .bind(snapshot.subject.argument_digest.as_str())
        .bind(snapshot.marker.as_uuid())
        .fetch_one(self.persistence.pool())
        .await?;
        let provider_key = provider_key
            .filter(|key| !key.is_empty())
            .ok_or_else(missing)?;
        let publication = match self.kind {
            Kind::VariantPlan => None,
            Kind::Publication => {
                let [entry] = snapshot.entries.as_slice() else {
                    return Err(missing());
                };
                if reference.as_str() != format!("publish-attempt:v1:{}", snapshot.marker.as_uuid())
                {
                    return Err(missing());
                }
                let mut tx = super::super::http::begin_http(&self.persistence).await?;
                let exact = super::super::meta_publication_entry::operator_exact_on(
                    &mut tx,
                    original,
                    &snapshot.subject,
                    snapshot.marker.as_uuid(),
                    entry.id.as_uuid(),
                    Some(&provider_key),
                )
                .await?;
                tx.commit().await?;
                Some(exact)
            }
        };
        let lookup = match &publication {
            Some((variant, attempt)) => mcp::frozen_receipt_request(
                original,
                &facts,
                meta_publication::LOOKUP,
                meta_publication::lookup_arguments(
                    meta_publication::expected_store(&original.arguments)?,
                    *variant,
                    attempt,
                ),
            )?,
            None => {
                let lookup = mcp::variant_lineage_request(original, &facts)?;
                if lookup.arguments["client_key"] != reference.as_str() {
                    return Err(missing());
                }
                lookup
            }
        };

        let connection = current(&self.persistence, &lookup, self.command.actor).await?;
        let audience = super::super::meta_financial::for_action(
            &self.persistence,
            &lookup,
            connection.pin.connection,
            &connection.endpoint,
            connection.pin.revision,
            connection.pin.credential_revision,
        )
        .await?;
        let client = self
            .persistence
            .meta_financial_client
            .get()
            .ok_or_else(missing)?;
        let identity =
            ReviewSessionIdentity::for_bearer(connection.endpoint.clone(), &connection.token);
        let (id, expires) = match super::super::meta_financial::receipt_admission(
            &self.persistence,
            original.scope.company,
            original.scope.run,
            &identity,
            connection.pin,
        )
        .await?
        {
            ReviewSessionAdmission::Granted { id, expires } => (id, expires),
            ReviewSessionAdmission::Deferred(at) => {
                return Err(AppError::McpPreparationDeferred(at));
            }
        };
        let authority = Arc::new(ReceiptAuthority {
            persistence: self.persistence.clone(),
            lookup: lookup.clone(),
            actor: self.command.actor,
            identity: identity.clone(),
            pin: connection.pin,
            lease: id,
        });
        let budget = McpSessionBudget::new(expires);
        let work = McpPreparation::new(expires, cancellation.child_token(), authority)
            .with_session_budget(budget.clone());
        let attempt: AppResult<Value> = async {
            let session = client
                .connect_prepared(&connection.endpoint, connection.token, work)
                .await
                .map_err(|_| {
                    budget
                        .retry_after()
                        .map(AppError::McpPreparationDeferred)
                        .unwrap_or_else(missing)
                })?;
            let result = async {
                if !discovery_matches(&lookup.contract, &session.discover().await?) {
                    return Err(missing());
                }
                let name = McpToolName::try_from(lookup.operation_key.as_str().to_owned())
                    .map_err(|_| missing())?;
                let receipt = match &audience {
                    Some(proof) => {
                        session
                            .call_with_financial_audience(&name, lookup.arguments, None, proof)
                            .await?
                    }
                    None => session.call(&name, lookup.arguments).await?,
                }
                .envelope();
                match &publication {
                    Some((variant, attempt)) => {
                        meta_publication::verify(
                            meta_publication::expected_store(&original.arguments)?,
                            *variant,
                            attempt,
                            &provider_key,
                            &receipt,
                        )?;
                    }
                    None => meta_lineage::verify_original(
                        original.operation_key.as_str(),
                        &original.arguments,
                        &provider_key,
                        &receipt,
                    )?,
                }
                Ok(receipt)
            }
            .await;
            let closed = session.close().await;
            let receipt = result?;
            closed?;
            Ok(receipt)
        }
        .await;
        let retry = budget.retry_after();
        let closed = mcp::review_permits::close(&self.persistence, &identity, id, retry).await;
        let receipt = match (attempt, retry) {
            (Err(_), Some(until)) => return Err(AppError::McpPreparationDeferred(until)),
            (result, _) => result?,
        };
        closed?;
        Ok(receipt)
    }
}

#[async_trait]
impl ActionEvidenceVerifier for Verifier {
    fn registration(&self) -> &EvidenceVerifierRegistration {
        &self.registration
    }

    async fn verify(
        &self,
        snapshot: &ReconciliationSnapshot,
        reference: &EvidenceRecordReference,
        cancellation: &CancellationToken,
    ) -> AppResult<EvidenceAttestation> {
        let [entry] = snapshot.entries.as_slice() else {
            return Err(missing());
        };
        let receipt = Box::pin(self.lookup(snapshot, reference, cancellation)).await?;
        let observed_at: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(self.persistence.pool())
            .await?;
        Ok(EvidenceAttestation {
            disposition: VerifiedDisposition::Applied {
                recovered_result: Some(receipt),
                request: AppliedEvidenceRequest::RemoteEntry(entry.id),
            },
            authoritative_reference: reference.clone(),
            observed_at,
            valid_until: observed_at + chrono::Duration::minutes(1),
            diagnostic: AttestationDiagnostic::new(self.registration.provider().clone()),
        })
    }
}
