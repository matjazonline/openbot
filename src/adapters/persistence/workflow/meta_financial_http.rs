//! Metadata-only selection of the paid checks in a protected request.
use super::mcp::review_permits::request::{self, Position};
use super::*;
use crate::{
    application::{
        use_cases::mcp::ReviewDiscoveryPin,
        workflow::{
            AdmissionSelection, AdmissionTarget,
            actions::{EvidenceInput, ReconcileActionCommand},
            mcp::{ReviewSessionAdmission, ReviewSessionIdentity},
        },
    },
    entities::mcp::McpEndpoint,
};
use chrono::{DateTime, Utc};
use secrecy::SecretString;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug, serde::Serialize))]
pub(crate) enum Purpose {
    VisibilityBefore,
    VisibilityAfter,
    StepBefore,
    StepAfter,
    HistoryBefore,
    HistoryAfter,
    Control,
    ReconciliationBeforeAssociation,
    ReconciliationAfterAssociation,
    ReconciliationBeforeSnapshot,
    ReconciliationAfterSnapshot,
    ReconciliationBeforeSettlement,
    ReconciliationAfterSettlement,
    ReceiptLookup,
    ReadBinding,
    AdmitBinding,
    RerunOriginal,
    ReadReviewAssembly,
}

use Purpose::*;

pub(crate) const VISIBILITY: [Purpose; 2] = [VisibilityBefore, VisibilityAfter];
pub(crate) const STEP: [Purpose; 2] = [StepBefore, StepAfter];
pub(crate) const HISTORY: [Purpose; 2] = [HistoryBefore, HistoryAfter];
const RECONCILIATION: [Purpose; 6] = [
    ReconciliationBeforeAssociation,
    ReconciliationAfterAssociation,
    ReconciliationBeforeSnapshot,
    ReconciliationAfterSnapshot,
    ReconciliationBeforeSettlement,
    ReconciliationAfterSettlement,
];

#[derive(Clone)]
pub(super) struct ScopePin {
    pub id: Uuid,
    pub identity: ReviewSessionIdentity,
    pub pin: ReviewDiscoveryPin,
    pub marketing: Option<crate::application::workflow::meta_financial::SourcePin>,
}

#[derive(Clone)]
struct NamedPosition {
    purpose: Purpose,
    subject: Uuid,
    position: Position,
    result: Option<Position>,
    result_only: bool,
}

pub(crate) struct RequestPlan {
    company: CompanyId,
    viewer: WorkflowActor,
    owner: [u8; 32],
    positions: Vec<NamedPosition>,
    rerun: Option<RerunRender>,
    admission: Option<AdmissionSelection>,
}

impl RequestPlan {
    pub(crate) fn new(
        company: CompanyId,
        viewer: WorkflowActor,
        route: &'static str,
        subject: Uuid,
        command: &[u8],
    ) -> Self {
        let mut digest = Sha256::new();
        digest.update(b"openbot-meta-protected-request-v1\0");
        digest.update(route.as_bytes());
        digest.update([0]);
        digest.update(company.as_uuid().as_bytes());
        digest.update(viewer.user_id().as_bytes());
        digest.update(subject.as_bytes());
        digest.update(command);
        Self {
            company,
            viewer,
            owner: digest.finalize().into(),
            positions: Vec::new(),
            rerun: None,
            admission: None,
        }
    }

    pub(crate) async fn add_run(
        &mut self,
        persistence: &PostgresPersistence,
        run: RunId,
        purposes: &[Purpose],
    ) -> AppResult<()> {
        if let Some(scope) = super::meta_financial::request_scope(
            persistence,
            self.company,
            run,
            Some(self.viewer.user_id()),
        )
        .await?
        {
            self.add_scope(&scope, run.as_uuid(), purposes);
        }
        Ok(())
    }

    pub(super) fn add_scope(&mut self, scope: &ScopePin, subject: Uuid, purposes: &[Purpose]) {
        self.positions
            .extend(purposes.iter().map(|purpose| NamedPosition {
                purpose: *purpose,
                subject,
                position: Position {
                    identity: scope.identity.clone(),
                    scope: scope.id,
                    pin: scope.pin,
                },
                result: None,
                result_only: false,
            }));
    }

    pub(crate) async fn add_reconciliation(
        &mut self,
        persistence: &PostgresPersistence,
        command: &ReconcileActionCommand,
    ) -> AppResult<()> {
        let Some(scope) = super::meta_financial::request_scope(
            persistence,
            self.company,
            command.scope.run,
            Some(self.viewer.user_id()),
        )
        .await?
        else {
            return Ok(());
        };
        let read = metadata_for_reconciliation(persistence, command).await?;
        let purposes = if read.recorded {
            &RECONCILIATION[..4]
        } else {
            &RECONCILIATION[..]
        };
        self.add_scope(&scope, command.scope.run.as_uuid(), purposes);
        if !read.recorded && read.native_receipt {
            let position = marketing_position(persistence, self.company, &scope).await?;
            self.positions.push(NamedPosition {
                purpose: ReceiptLookup,
                subject: command.scope.run.as_uuid(),
                position,
                result: None,
                result_only: false,
            });
        }
        Ok(())
    }

    pub(super) fn set_admission(&mut self, selection: AdmissionSelection) {
        self.admission = Some(selection);
    }

    pub(super) fn set_rerun(&mut self, render: RerunRender) {
        self.rerun = Some(render);
    }

    pub(super) fn add_rerun_panes(
        &mut self,
        original: Uuid,
        original_scope: Option<&ScopePin>,
        target_scope: Option<&ScopePin>,
    ) {
        let same_identity = original_scope
            .zip(target_scope)
            .is_some_and(|(left, right)| {
                left.identity.endpoint.as_str() == right.identity.endpoint.as_str()
                    && left.identity.credential == right.identity.credential
            });
        if let Some(scope) = original_scope {
            let start = self.positions.len();
            self.add_scope(scope, original, &VISIBILITY);
            if let Some(target) = target_scope.filter(|_| same_identity) {
                for entry in &mut self.positions[start..] {
                    entry.result = Some(scope_position(target));
                }
            }
        }
        if let Some(scope) = target_scope.filter(|_| !same_identity) {
            let start = self.positions.len();
            self.add_scope(scope, original, &VISIBILITY);
            for entry in &mut self.positions[start..] {
                entry.result = Some(entry.position.clone());
                entry.result_only = true;
            }
        }
    }

    fn owner(&self) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update(self.owner);
        if let Some(rerun) = &self.rerun {
            digest.update(rerun.original.as_uuid().as_bytes());
        }
        if let Some(selection) = &self.admission {
            update_selection(&mut digest, selection);
        }
        for entry in &self.positions {
            digest.update([entry.purpose as u8, u8::from(entry.result_only)]);
            digest.update(entry.subject.as_bytes());
            update_position(&mut digest, &entry.position);
            if let Some(result) = &entry.result {
                digest.update([1]);
                update_position(&mut digest, result);
            } else {
                digest.update([0]);
            }
        }
        digest.finalize().into()
    }

    pub(crate) async fn admit(
        self,
        persistence: &PostgresPersistence,
        cutoff: Option<DateTime<Utc>>,
    ) -> AppResult<Option<Arc<ActiveRequest>>> {
        if self.positions.is_empty() {
            return Ok(None);
        }
        let plan = request::Plan::new(
            self.company,
            self.viewer.user_id(),
            self.owner(),
            self.positions
                .iter()
                .map(|entry| entry.position.clone())
                .collect(),
        )?;
        let turn = match request::reserve(persistence, &plan, cutoff).await? {
            request::Admission::Granted(turn) => turn,
            request::Admission::Deferred(at) => return Err(AppError::McpPreparationDeferred(at)),
        };
        #[cfg(test)]
        super::meta_r49_observation::record(|| super::meta_r49_observation::Evidence::Opened {
            turn: turn.fixture_identity(),
            invocation: super::meta_r49_observation::invocation(),
            viewer: self.viewer.user_id(),
            expires: turn.expires,
            named_positions: self
                .positions
                .iter()
                .map(|entry| (entry.purpose, entry.subject, (&entry.position).into()))
                .collect(),
        });
        Ok(Some(Arc::new(ActiveRequest {
            turn,
            positions: self.positions,
            state: Mutex::new(RequestState::default()),
            rerun: self.rerun,
            admission: self.admission,
        })))
    }
}

pub(crate) struct ActiveRequest {
    turn: request::Turn,
    positions: Vec<NamedPosition>,
    state: Mutex<RequestState>,
    rerun: Option<RerunRender>,
    admission: Option<AdmissionSelection>,
}

#[derive(Default)]
struct RequestState {
    used: u16,
    rendered: Option<RunId>,
}

pub(super) struct RerunRender {
    pub original: RunId,
    pub command: IdempotencyKey,
    pub selection: Option<AdmissionSelection>,
    pub runtime_scope: Option<Uuid>,
}

impl ActiveRequest {
    pub(super) async fn charge(
        &self,
        persistence: &PostgresPersistence,
        subject: Uuid,
        purpose: Purpose,
        expected: &Position,
    ) -> AppResult<ReviewSessionAdmission> {
        #[cfg(test)]
        let start = (super::meta_r49_observation::enabled()
            || super::meta_r51_observation::enabled())
        .then(Utc::now);
        let (ordinal, reserved) = self.take(subject, purpose, expected)?;
        let result = self
            .turn
            .charge(persistence, ordinal, reserved, expected)
            .await;
        #[cfg(test)]
        match &result {
            Ok(ReviewSessionAdmission::Granted { id, expires }) => {
                super::meta_r49_observation::record(|| {
                    super::meta_r49_observation::Evidence::RequestCharge(Box::new(
                        super::meta_r49_observation::PaidUse {
                            turn: self.turn.fixture_identity(),
                            invocation: super::meta_r49_observation::invocation(),
                            ordinal,
                            subject,
                            purpose,
                            reserved: reserved.into(),
                            actual: expected.into(),
                            debit: *id,
                            expires: *expires,
                            charge_started: start.unwrap(),
                        },
                    ))
                });
            }
            Ok(ReviewSessionAdmission::Deferred(until)) => {
                super::meta_r49_observation::marker("charge_deferred", || {
                    serde_json::json!({
                        "turn": self.turn.fixture_identity(), "ordinal": ordinal, "purpose": purpose,
                        "subject": subject, "until": until, "invocation": super::meta_r49_observation::invocation(),
                    })
                });
            }
            Err(_) => {
                super::meta_r49_observation::marker("charge_error", || {
                    serde_json::json!({
                        "turn": self.turn.fixture_identity(), "ordinal": ordinal, "purpose": purpose,
                        "subject": subject, "invocation": super::meta_r49_observation::invocation(),
                    })
                });
            }
        }
        result
    }

    #[cfg(test)]
    pub(super) fn fixture_identity(&self) -> super::meta_r49_observation::RequestTurn {
        self.turn.fixture_identity()
    }

    fn take(
        &self,
        subject: Uuid,
        purpose: Purpose,
        expected: &Position,
    ) -> AppResult<(u8, &Position)> {
        let mut state = self.state.lock().map_err(|_| denied())?;
        let (index, named) = self
            .positions
            .iter()
            .enumerate()
            .find(|(index, named)| {
                if state.used & (1 << *index) != 0 || named.purpose != purpose {
                    return false;
                }
                let ordinary = !named.result_only
                    && named.subject == subject
                    && matches_position(&named.position, expected);
                let rendered = state.rendered.is_some_and(|run| run.as_uuid() == subject)
                    && named
                        .result
                        .as_ref()
                        .is_some_and(|result| matches_position(result, expected));
                ordinary || rendered
            })
            .ok_or_else(denied)?;
        state.used |= 1 << index;
        Ok((index as u8, &named.position))
    }

    pub(super) fn expires_at(&self) -> DateTime<Utc> {
        self.turn.expires
    }

    pub(super) fn matches_admission(&self, selection: AdmissionSelection) -> bool {
        self.admission.is_none_or(|expected| expected == selection)
            && self
                .rerun
                .as_ref()
                .is_none_or(|rerun| rerun.selection == Some(selection))
    }

    pub(crate) async fn bind_rerun_result(
        &self,
        persistence: &PostgresPersistence,
        run: RunId,
    ) -> AppResult<()> {
        let Some(render) = &self.rerun else {
            return Ok(());
        };
        let selection = render.selection.ok_or_else(denied)?;
        let matched: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM workflow_admission_commands c
             JOIN workflow_runs r ON (r.company_id,r.id)=(c.company_id,c.run_id)
             WHERE (c.company_id,c.command_key,r.id,r.rerun_of_run_id,r.binding_id,
                    r.binding_revision,r.version_id,r.actor_id)=($1,$2,$3,$4,$5,$6,$7,$8)
               AND r.meta_financial_scope IS NOT DISTINCT FROM $9)",
        )
        .bind(selection.company.as_uuid())
        .bind(render.command.as_str())
        .bind(run.as_uuid())
        .bind(render.original.as_uuid())
        .bind(selection.binding.as_uuid())
        .bind(i64::try_from(selection.revision.get()).map_err(|_| denied())?)
        .bind(selection.version.as_uuid())
        .bind(selection.actor.user_id())
        .bind(render.runtime_scope)
        .fetch_one(persistence.pool())
        .await?;
        if !matched || matches!(selection.target, AdmissionTarget::Run(saved) if saved != run) {
            return Err(denied());
        }
        let mut state = self.state.lock().map_err(|_| denied())?;
        if state.rendered.is_some_and(|saved| saved != run) {
            return Err(denied());
        }
        state.rendered = Some(run);
        Ok(())
    }

    pub(crate) async fn finish(&self, persistence: &PostgresPersistence) -> AppResult<()> {
        self.turn.finish(persistence).await
    }
}

fn denied() -> AppError {
    crate::application::workflow::meta_financial::denied()
}

fn scope_position(scope: &ScopePin) -> Position {
    Position {
        identity: scope.identity.clone(),
        scope: scope.id,
        pin: scope.pin,
    }
}

fn update_selection(digest: &mut Sha256, selection: &AdmissionSelection) {
    digest.update(selection.binding.as_uuid().as_bytes());
    digest.update(selection.revision.get().to_be_bytes());
    digest.update(selection.version.as_uuid().as_bytes());
    digest.update(selection.actor.user_id().as_bytes());
    match selection.target {
        AdmissionTarget::Current => digest.update([0]),
        AdmissionTarget::Run(run) => {
            digest.update([1]);
            digest.update(run.as_uuid().as_bytes());
        }
        AdmissionTarget::Refusal(id) => {
            digest.update([2]);
            digest.update(id.as_bytes());
        }
    }
}

fn update_position(digest: &mut Sha256, position: &Position) {
    digest.update(position.identity.endpoint.as_str().as_bytes());
    digest.update([0]);
    digest.update(position.identity.credential);
    digest.update(position.scope.as_bytes());
    digest.update(position.pin.company.as_bytes());
    digest.update(position.pin.connection.as_bytes());
    digest.update(position.pin.revision.to_be_bytes());
    digest.update(position.pin.credential_revision.to_be_bytes());
}

fn matches_position(left: &Position, right: &Position) -> bool {
    left.scope == right.scope
        && left.identity.endpoint.as_str() == right.identity.endpoint.as_str()
        && left.identity.credential == right.identity.credential
        && left.pin.company == right.pin.company
        && left.pin.connection == right.pin.connection
        && left.pin.revision == right.pin.revision
        && left.pin.credential_revision == right.pin.credential_revision
}

struct ReconciliationMetadata {
    recorded: bool,
    native_receipt: bool,
}

#[derive(sqlx::FromRow)]
struct CommandShape {
    operation_key: String,
    recorded: bool,
}

async fn metadata_for_reconciliation(
    persistence: &PostgresPersistence,
    command: &ReconcileActionCommand,
) -> AppResult<ReconciliationMetadata> {
    command.request_digest()?;
    let shape: CommandShape = sqlx::query_as(
        "SELECT i.operation_key, EXISTS(SELECT FROM workflow_action_evidence_commands c
             WHERE (c.company_id,c.run_id,c.execution_id,c.invocation_id,c.argument_digest,c.dispatch_id,c.actor_id,c.command_key)
                  =($1,$2,$3,$4,$5,$6,$7,$8)) AS recorded
         FROM workflow_action_dispatches d
         JOIN workflow_action_intents i ON (i.company_id,i.run_id,i.execution_id,i.id,i.argument_digest)
              =(d.company_id,d.run_id,d.execution_id,d.invocation_id,d.argument_digest)
         WHERE (d.company_id,d.run_id,d.execution_id,d.invocation_id,d.argument_digest,d.id,d.effect_kind)
              =($1,$2,$3,$4,$5,$6,$9)",
    )
    .bind(command.scope.company.as_uuid())
    .bind(command.scope.run.as_uuid())
    .bind(command.scope.execution.as_uuid())
    .bind(command.subject.invocation.as_uuid())
    .bind(command.subject.argument_digest.as_str())
    .bind(command.marker.as_uuid())
    .bind(command.actor.user_id())
    .bind(command.command_key.as_str())
    .bind(command.target.effect_kind())
    .fetch_optional(persistence.pool())
    .await?
    .ok_or_else(|| AppError::NotFound("workflow".into()))?;
    let native_receipt = match &command.input {
        EvidenceInput::VerifiedReference { registration, .. } => matches!(
            (registration.as_str(), shape.operation_key.as_str()),
            (
                "bizi44-meta-variant-plan-v1",
                "reserve_variant_plan" | "create_variant"
            ) | ("bizi44-meta-publication-v1", "propose_publish_variant")
        ),
        EvidenceInput::UnknownNote { .. } => false,
    };
    Ok(ReconciliationMetadata {
        recorded: shape.recorded,
        native_receipt,
    })
}

async fn marketing_position(
    persistence: &PostgresPersistence,
    company: CompanyId,
    scope: &ScopePin,
) -> AppResult<Position> {
    let source = scope
        .marketing
        .as_ref()
        .ok_or_else(crate::application::workflow::meta_financial::denied)?;
    let (endpoint, envelope): (String, String) = sqlx::query_as(
        "SELECT c.endpoint_url,k.envelope FROM company_mcp_connections c
         JOIN company_mcp_credentials k ON (k.company_id,k.connection_id)=(c.company_id,c.id)
         WHERE (c.company_id,c.id,c.revision,c.credential_revision)=($1,$2,$3,$4)
           AND c.enabled AND c.deleted_at IS NULL AND c.auth_type='bearer'",
    )
    .bind(company.as_uuid())
    .bind(source.connection)
    .bind(source.revision)
    .bind(source.credential_revision)
    .fetch_optional(persistence.pool())
    .await?
    .ok_or_else(|| AppError::NotFound("workflow".into()))?;
    let endpoint = McpEndpoint::try_from(endpoint)
        .map_err(|_| crate::application::workflow::meta_financial::denied())?;
    let token: SecretString = persistence.credential_cipher()?.open_envelope(
        &crate::adapters::persistence::credentials::envelope::CredentialContext::company_mcp_credential(
            company.as_uuid(), source.connection,
        ),
        &envelope,
    )?;
    Ok(Position {
        identity: ReviewSessionIdentity::for_bearer(endpoint, &token),
        scope: scope.id,
        pin: ReviewDiscoveryPin {
            company: company.as_uuid(),
            connection: source.connection,
            revision: source.revision,
            credential_revision: source.credential_revision,
        },
    })
}

pub(crate) async fn run_association(
    persistence: &PostgresPersistence,
    company: CompanyId,
    run: RunId,
) -> AppResult<crate::application::workflow::RelatedAssociation> {
    let columns = sqlx::query_as::<_, (Option<Uuid>, Option<Uuid>, Option<Uuid>)>(
        "SELECT channel_id,principal_id,thread_id FROM workflow_runs WHERE (company_id,id)=($1,$2)",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_optional(persistence.pool())
    .await?
    .ok_or_else(|| AppError::NotFound("Workflow run not found".into()))?;
    super::association::association_from_columns(super::association::AssociationColumns {
        channel_id: columns.0,
        principal_id: columns.1,
        thread_id: columns.2,
    })
}
