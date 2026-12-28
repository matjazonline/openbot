use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::{
    application::app_error::{AppError, AppResult},
    application::workflow::RunRevision,
    application::workflow::binding::{ResourceReadiness, ResourceStatus},
    domain::workflow::{ActionCoverageDigest, ActionRemoteMarkerId},
};

use super::super::{ActionScope, ActionTarget, ApprovalSubject, ArgumentDigest, FrozenAction};
use super::{
    ActionEvidenceVerifier, AppliedEvidenceRequest, EvidenceInput, EvidenceVerifierRegistration,
    ReconcileActionCommand, ReconciliationTarget, VerifiedEvidence, hash, invalid,
};

/// Immutable evidence inputs that disclose no erased action arguments or delivery content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErasedOperation {
    pub scope: ActionScope,
    pub target: ActionTarget,
    pub registration_operation: ArgumentDigest,
    pub operation_digest: String,
    pub contract_name: crate::domain::workflow::TypeName,
    pub provider_key: Option<String>,
    pub method: Option<String>,
    pub destination_digest: Option<String>,
    pub body_digest: Option<String>,
    pub path_digest: Option<String>,
}

impl ErasedOperation {
    pub fn from_action(action: &FrozenAction) -> AppResult<Self> {
        let request = action.request();
        let fingerprint = super::super::replay_subject(&request.contract, &request.target)?;
        Ok(Self {
            scope: action.scope(),
            target: request.target.clone(),
            registration_operation: ArgumentDigest(format!("{:x}", Sha256::digest(fingerprint))),
            operation_digest: action.operation_digest().as_str().to_owned(),
            contract_name: request.contract.contract.name.clone(),
            provider_key: None,
            method: None,
            destination_digest: None,
            body_digest: request.arguments.get("body").map(hash).transpose()?,
            path_digest: request.arguments.get("path").map(hash).transpose()?,
        })
    }

    pub(crate) fn bind_http(
        &mut self,
        request: &crate::application::workflow::http::HttpRequest,
        destination: &url::Url,
    ) -> AppResult<()> {
        self.method = Some(request.method.as_str().into());
        self.destination_digest = Some(format!("{:x}", Sha256::digest(destination.as_str())));
        let path = &destination[url::Position::BeforePath..];
        self.path_digest = Some(hash(&serde_json::Value::String(path.into()))?);
        self.body_digest = request.body.as_ref().map(hash).transpose()?;
        Ok(())
    }

    pub fn resource(&self) -> Uuid {
        match self.target {
            ActionTarget::Connection { resource, .. } | ActionTarget::Local { resource, .. } => {
                resource
            }
        }
    }

    pub fn require_current(&self, status: &ResourceStatus) -> AppResult<()> {
        let kind = match &self.target {
            ActionTarget::Connection { resource_kind, .. }
            | ActionTarget::Local { resource_kind, .. } => resource_kind,
        };
        if !status.authorized
            || status.readiness != ResourceReadiness::Ready
            || status.id.as_uuid() != self.resource()
            || status.company_id != self.scope.company
            || &status.kind != kind
            || status.supported_contracts.len() > 256
            || !status.supported_contracts.contains(&self.contract_name)
        {
            return Err(AppError::NotFound("Workflow resource".into()));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErasedDelivery {
    pub delivery: Uuid,
    pub part: Uuid,
    pub recipient_digest: String,
    pub message_id: String,
    pub content_digest: String,
    pub transport: String,
    pub request_started_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ErasedEffectSnapshot {
    pub operation: ErasedOperation,
    pub subject: ApprovalSubject,
    pub marker: ActionRemoteMarkerId,
    pub marker_created_at: DateTime<Utc>,
    pub entries: Vec<(Uuid, DateTime<Utc>)>,
    pub delivery: Option<ErasedDelivery>,
    pub revision: RunRevision,
    #[serde(skip)]
    pub database_now: DateTime<Utc>,
}

impl ErasedEffectSnapshot {
    pub fn coverage(&self) -> AppResult<ActionCoverageDigest> {
        let value = serde_json::to_value(self).map_err(|_| invalid())?;
        ActionCoverageDigest::parse(hash(&value)?).map_err(|_| invalid())
    }

    pub fn owns(&self, command: &ReconcileActionCommand) -> bool {
        self.operation.scope == command.scope
            && self.subject == command.subject
            && self.marker == command.marker
            && match (command.target, &self.delivery) {
                (ReconciliationTarget::Remote, None) => true,
                (ReconciliationTarget::MessageDelivery { delivery, .. }, Some(subject)) => {
                    delivery == subject.delivery
                }
                _ => false,
            }
    }
}

pub(super) async fn verify_erased_effect(
    verifier: Option<&dyn ActionEvidenceVerifier>,
    command: &ReconcileActionCommand,
    snapshot: &ErasedEffectSnapshot,
    stop: &tokio_util::sync::CancellationToken,
) -> AppResult<VerifiedEvidence> {
    let EvidenceInput::VerifiedReference {
        registration,
        reference,
    } = &command.input
    else {
        return VerifiedEvidence::unresolved_erased(command, snapshot);
    };
    let verifier = verifier.ok_or_else(invalid)?;
    let installed = verifier.registration();
    if installed.id() != registration || !matches_erased(installed, snapshot) {
        return Err(invalid());
    }
    let start = std::time::Instant::now();
    if let Some(attestation) = verifier.verify_erased(snapshot, reference, stop).await? {
        let timestamp = snapshot.database_now
            + chrono::Duration::from_std(start.elapsed()).map_err(|_| invalid())?;
        VerifiedEvidence::issue_erased(command, snapshot, installed, attestation, timestamp)
    } else {
        VerifiedEvidence::unresolved_erased(command, snapshot)
    }
}

pub(super) fn matches_erased(
    registration: &EvidenceVerifierRegistration,
    snapshot: &ErasedEffectSnapshot,
) -> bool {
    registration.company() == snapshot.operation.scope.company
        && registration.operation() == &snapshot.operation.registration_operation
        && snapshot
            .delivery
            .as_ref()
            .is_none_or(|delivery| delivery.transport == registration.provider().as_str())
}

pub(super) fn erased_attribution_valid(
    snapshot: &ErasedEffectSnapshot,
    request: AppliedEvidenceRequest,
    observed_at: DateTime<Utc>,
) -> bool {
    match (request, &snapshot.delivery) {
        (AppliedEvidenceRequest::Delivery { accepted_at }, Some(delivery)) => {
            accepted_at >= delivery.request_started_at && accepted_at <= observed_at
        }
        (AppliedEvidenceRequest::RemoteEntry(id), None) => {
            snapshot.entries.iter().any(|entry| entry.0 == id.as_uuid())
        }
        _ => false,
    }
}
