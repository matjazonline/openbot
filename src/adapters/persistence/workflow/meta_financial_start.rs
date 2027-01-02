//! Counted preparation for a protected MCP start before a workflow attempt exists.
use super::mcp::review_permits::{
    self,
    authority::{self, Turn},
    joint,
};
use super::{
    meta_financial as financial,
    meta_financial_park::{Kind, StartWitness},
    *,
};
use crate::application::{
    services::mcp_client::{McpPreparationFailure, McpPreparationResult, McpRequestAuthority},
    use_cases::mcp::ReviewDiscoveryPin,
    workflow::{
        actions::{ActionScope, FrozenAction, freeze_action},
        activation::{ActivatedExecution, ActivationRequest},
        http::PreparedAuthentication,
        lease::{LeasePolicy, WorkflowFence, WorkflowWorkerId},
        mcp::{
            McpActionUse, McpUse, PendingMcpPermit, ReviewSessionAdmission, ReviewSessionIdentity,
        },
    },
};
use chrono::{DateTime, Utc};
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

pub(crate) enum PendingMcp {
    Ordinary,
    Unavailable,
    Ready(Box<McpStart>),
}

pub(crate) struct McpStart {
    pub(crate) action: FrozenAction,
    pub(super) scope: ActivationRequest,
    pub(super) activation: ActivatedExecution,
    pub(super) witness: StartWitness,
    pub(super) authority: financial::PendingAuthority,
    peer: ReviewSessionIdentity,
    peer_pin: ReviewDiscoveryPin,
    data: ReviewSessionIdentity,
    data_pin: ReviewDiscoveryPin,
    audience_turn: Turn,
    data_turn: Turn,
}

impl McpStart {
    pub(crate) async fn load(
        persistence: &PostgresPersistence,
        scope: ActivationRequest,
    ) -> AppResult<PendingMcp> {
        if !financial::is_restricted(persistence.pool(), scope.company, scope.run).await? {
            return Ok(PendingMcp::Ordinary);
        }
        let Some(authority) = financial::PendingAuthority::load(persistence, scope).await? else {
            return Ok(PendingMcp::Unavailable);
        };
        let mut tx = super::http::begin_http(persistence).await?;
        let Some(witness) =
            StartWitness::read_on(&mut tx, scope, authority.financial(), Kind::ActionUnentered)
                .await?
        else {
            return Ok(PendingMcp::Unavailable);
        };
        if authority.position() != (witness.ordinal, witness.park) {
            return Ok(PendingMcp::Unavailable);
        }
        let Some(activation) = super::activation::preview_on(&mut tx, scope).await? else {
            return Ok(PendingMcp::Unavailable);
        };
        let action_scope = ActionScope {
            company: scope.company,
            run: scope.run,
            execution: scope.execution,
        };
        let facts = super::http::runtime::facts(&mut tx, action_scope).await?;
        if facts
            .bundle
            .compiled()
            .graph()
            .definition()
            .steps
            .get(&activation.step)
            .is_none_or(|step| step.step_type.as_str() != "mcp.call")
        {
            return Ok(PendingMcp::Unavailable);
        }
        let request = super::mcp::step_request(action_scope, &facts, &activation.inputs)?;
        let connection = super::mcp::mcp_target(&request.target)?;
        let current: Option<(i64, i64)> = sqlx::query_as(
            "SELECT revision,credential_revision FROM company_mcp_connections
             WHERE (company_id,id)=($1,$2) AND enabled AND deleted_at IS NULL AND auth_type='bearer'",
        )
        .bind(scope.company.as_uuid()).bind(connection)
        .fetch_optional(&mut *tx).await?;
        tx.commit().await?;
        let Some((revision, credential_revision)) = current else {
            authority.defer_unavailable(persistence).await?;
            return Ok(PendingMcp::Unavailable);
        };
        let usage = match persistence.mcp_use(&request).await {
            Ok(usage) => usage,
            Err(AppError::Forbidden(_) | AppError::McpAuthentication) => {
                authority.defer_unavailable(persistence).await?;
                return Ok(PendingMcp::Unavailable);
            }
            Err(error) => return Err(error),
        };
        if usage.approval_required {
            let (peer, peer_pin) = authority.identity(persistence)?;
            let data_pin = ReviewDiscoveryPin {
                company: scope.company.as_uuid(),
                connection,
                revision,
                credential_revision,
            };
            Box::pin(joint::retire_approval_wait(
                persistence,
                &request,
                scope,
                authority.financial(),
                &witness,
                (&peer, peer_pin),
                (usage.endpoint.as_str(), data_pin),
            ))
            .await?;
            authority.defer_unavailable(persistence).await?;
            return Ok(PendingMcp::Unavailable);
        }
        let PreparedAuthentication::ConnectionOwned(Some(token)) = &usage.authentication else {
            authority.defer_unavailable(persistence).await?;
            return Ok(PendingMcp::Unavailable);
        };
        if usage.financial.is_none() || usage.credential_revision != credential_revision {
            authority.defer_unavailable(persistence).await?;
            return Ok(PendingMcp::Unavailable);
        }
        let action = freeze_action(request)?;
        let (peer, peer_pin) = authority.identity(persistence)?;
        let data = ReviewSessionIdentity::for_bearer(usage.endpoint, token);
        // Native audience and data roles have distinct, validated endpoint paths.
        if peer.endpoint == data.endpoint {
            authority.defer_unavailable(persistence).await?;
            return Ok(PendingMcp::Unavailable);
        }
        let audience_turn = Turn {
            scope,
            financial: authority.financial(),
            id: Uuid::new_v4(),
            size: 2,
        };
        let data_turn = Turn {
            size: 1,
            ..audience_turn
        };
        Ok(PendingMcp::Ready(Box::new(Self {
            action,
            scope,
            activation,
            witness,
            authority,
            peer,
            peer_pin,
            data,
            data_pin: ReviewDiscoveryPin {
                company: scope.company.as_uuid(),
                connection,
                revision,
                credential_revision,
            },
            audience_turn,
            data_turn,
        })))
    }

    #[cfg(test)]
    pub(crate) fn fixture_keys(&self) -> [(ReviewSessionIdentity, ReviewDiscoveryPin); 2] {
        [
            (self.peer.clone(), self.peer_pin),
            (self.data.clone(), self.data_pin),
        ]
    }

    #[cfg(test)]
    pub(crate) fn fixture_position(&self) -> (ActivationRequest, i32, Option<Uuid>, Uuid) {
        (
            self.scope,
            self.witness.ordinal,
            self.witness.park,
            self.generation(),
        )
    }

    pub(super) fn generation(&self) -> Uuid {
        self.audience_turn.id
    }

    fn audience_leg(&self) -> joint::Leg<'_> {
        joint::Leg {
            identity: &self.peer,
            pin: self.peer_pin,
            turn: self.audience_turn,
        }
    }

    fn data_leg(&self) -> joint::Leg<'_> {
        joint::Leg {
            identity: &self.data,
            pin: self.data_pin,
            turn: self.data_turn,
        }
    }

    pub(super) fn publication_grant(
        &self,
        worker: WorkflowWorkerId,
        policy: LeasePolicy,
    ) -> Option<super::publication_restart::Grant<'_>> {
        self.is_managed_publication()
            .then_some(super::publication_restart::Grant {
                action: &self.action,
                worker,
                policy,
            })
    }

    fn is_managed_publication(&self) -> bool {
        super::meta_publication_entry::candidate(&self.action)
            && url::Url::parse(self.data.endpoint.as_str()).is_ok_and(|endpoint| {
                endpoint.path() == "/mcp/marketing" && endpoint.query().is_none()
            })
    }

    pub(crate) async fn admit(
        &self,
        persistence: &PostgresPersistence,
        worker: WorkflowWorkerId,
        policy: LeasePolicy,
    ) -> AppResult<bool> {
        match joint::reserve(
            persistence,
            self.audience_leg(),
            self.data_leg(),
            joint::PendingPosition {
                ordinal: self.witness.ordinal,
                park: self.witness.park,
            },
            self.publication_grant(worker, policy),
        )
        .await?
        {
            joint::Admission::Granted => {}
            joint::Admission::PublicationHeld => return Ok(false),
            joint::Admission::Deferred(at) => return Err(AppError::McpPreparationDeferred(at)),
        }
        self.authority
            .check(persistence, self.audience_turn, 0)
            .await?;
        Ok(true)
    }

    pub(crate) async fn prepare_data(
        &self,
        persistence: &PostgresPersistence,
        cancel: CancellationToken,
    ) -> AppResult<(McpUse, PendingMcpPermit, Arc<DataSessionOwner>)> {
        let request = self.action.request();
        let usage = persistence.mcp_use(request).await?;
        if usage.approval_required
            || usage.financial.is_none()
            || usage.credential_revision != self.data_pin.credential_revision
            || usage.endpoint != self.data.endpoint
        {
            return Err(crate::application::workflow::meta_financial::denied());
        }
        let turn = self.data_turn;
        let purpose = 0;
        let started = tokio::time::Instant::now();
        let (admission, observed_at) =
            authority::charge(persistence, &self.data, self.data_pin, turn, purpose).await?;
        let (lease, expires) = match admission {
            ReviewSessionAdmission::Granted { id, expires } => (id, expires),
            ReviewSessionAdmission::Deferred(at) => {
                return Err(AppError::McpPreparationDeferred(at));
            }
        };
        let owner = Arc::new(DataSessionOwner {
            persistence: persistence.clone(),
            scope: self.scope,
            financial: self.authority.financial(),
            witness: self.witness.clone(),
            request: request.clone(),
            identity: self.data.clone(),
            pin: self.data_pin,
            lease,
            turn: turn.id,
            purpose,
            // Joint tickets share the run deadline. Project the paid turn from
            // the database timestamp without crediting SQL or network latency.
            deadline: started + (expires - observed_at).to_std().unwrap_or_default(),
            fence: Mutex::new(None),
        });
        let permit = PendingMcpPermit {
            identity: self.data.clone(),
            lease,
            expires,
            authority: owner.clone(),
            cancel,
        };
        Ok((usage, permit, owner))
    }

    pub(crate) async fn authorize_entry(&self, persistence: &PostgresPersistence) -> AppResult<()> {
        self.authority
            .check(persistence, self.audience_turn, 1)
            .await
    }

    pub(super) async fn lock_on(&self, db: &mut PgConnection) -> AppResult<()> {
        joint::lock_start_pair(db, self.audience_leg(), self.data_leg()).await
    }

    pub(super) async fn verify_on(
        &self,
        db: &mut PgConnection,
        (owner, session): (
            &DataSessionOwner,
            &crate::application::workflow::mcp::PendingMcpSession,
        ),
    ) -> AppResult<bool> {
        if !self
            .witness
            .matches_on(db, self.scope, self.authority.financial())
            .await?
        {
            return Ok(false);
        }
        if !paid_on(db, self.audience_leg()).await? || !paid_on(db, self.data_leg()).await? {
            return Ok(false);
        }
        if owner.turn != self.generation()
            || owner.scope != self.scope
            || session.lease_id() != Some(owner.lease)
        {
            return Ok(false);
        }
        owner.debit_live_on(db).await
    }

    pub(crate) async fn defer(
        &self,
        persistence: &PostgresPersistence,
        until: DateTime<Utc>,
        policy: LeasePolicy,
    ) -> AppResult<()> {
        if Box::pin(self.release_publication_preparation(persistence, Some(until), policy)).await? {
            return Ok(());
        }
        joint::end_turn(persistence, self.audience_leg(), self.data_leg(), false).await?;
        financial::defer_activation(
            persistence,
            self.scope,
            self.authority.financial(),
            (self.witness.ordinal, self.witness.park),
            until,
        )
        .await
    }

    /// Preserving a pending wait keeps its queue order and immutable no-entry owner.
    pub(crate) async fn release(
        &self,
        persistence: &PostgresPersistence,
        finished: bool,
        policy: LeasePolicy,
    ) -> AppResult<()> {
        if !finished
            && Box::pin(self.release_publication_preparation(persistence, None, policy)).await?
        {
            return Ok(());
        }
        joint::end_turn(persistence, self.audience_leg(), self.data_leg(), finished).await
    }

    async fn release_publication_preparation(
        &self,
        persistence: &PostgresPersistence,
        until: Option<DateTime<Utc>>,
        policy: LeasePolicy,
    ) -> AppResult<bool> {
        if !self.is_managed_publication() {
            return Ok(false);
        }
        let scope = self.scope;
        let mut tx = super::http::begin_http(persistence).await?;
        let owner: Option<(Uuid, bool)> = sqlx::query_as(
            "SELECT turn_id,cleared_at IS NOT NULL FROM workflow_mcp_publication_recovery
             WHERE (company_id,run_id,execution_id,job_id)=($1,$2,$3,$4)",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(scope.job.0)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((turn, cleared)) = owner else {
            tx.rollback().await?;
            return Ok(false);
        };
        if cleared {
            tx.rollback().await?;
            return Ok(false);
        }
        if turn != self.generation() {
            tx.rollback().await?;
            return Ok(true);
        }
        self.lock_on(&mut tx).await?;
        if super::lease::lock_scope(&mut tx, scope, policy.attempt_bound())
            .await?
            .is_none()
            || joint::end_turn_on(&mut tx, self.audience_leg(), false).await? != 2
        {
            tx.rollback().await?;
            return Ok(true);
        }
        if let Some(until) = until
            && !financial::defer_activation_on(
                &mut *tx,
                scope,
                self.authority.financial(),
                (self.witness.ordinal, self.witness.park),
                until,
            )
            .await?
        {
            tx.rollback().await?;
            return Ok(true);
        }
        sqlx::query(
            "DELETE FROM workflow_mcp_publication_recovery
          WHERE (company_id,run_id,execution_id,job_id,turn_id)=($1,$2,$3,$4,$5)",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(scope.job.0)
        .bind(self.generation())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }
}

pub(super) async fn paid_on(db: &mut PgConnection, leg: joint::Leg<'_>) -> AppResult<bool> {
    let scope = leg.turn.scope;
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM workflow_mcp_review_tickets
         WHERE (endpoint,credential,company_id,run_id,execution_id,authority_job_id,turn_id)=($1,$2,$3,$4,$5,$6,$7)
           AND (authority_scope_id,authority_connection_id,authority_revision,authority_credential_revision)
                 =($8,$9,$10,$11)
           AND authority_used=authority_size AND authority_size=$12
           AND turn_expires_at>clock_timestamp())",
    )
    .bind(leg.identity.endpoint.as_str()).bind(leg.identity.credential.as_slice())
    .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
    .bind(scope.job.0).bind(leg.turn.id).bind(leg.turn.financial).bind(leg.pin.connection)
    .bind(leg.pin.revision).bind(leg.pin.credential_revision).bind(leg.turn.size)
    .fetch_one(db).await.map_err(Into::into)
}

pub(crate) struct DataSessionOwner {
    persistence: PostgresPersistence,
    scope: ActivationRequest,
    financial: Uuid,
    witness: StartWitness,
    request: crate::application::workflow::actions::ActionRequest,
    identity: ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    lease: Uuid,
    turn: Uuid,
    purpose: i16,
    deadline: tokio::time::Instant,
    fence: Mutex<Option<WorkflowFence>>,
}

impl DataSessionOwner {
    pub(crate) fn deadline(&self) -> tokio::time::Instant {
        self.deadline
    }

    pub(crate) fn confirmed(&self, fence: WorkflowFence) -> AppResult<()> {
        if fence.scope != self.scope || fence.generation.0 != self.turn {
            return Err(crate::application::workflow::meta_financial::denied());
        }
        let mut current = self.fence.lock().map_err(|_| invalid())?;
        if current.is_some() {
            return Err(crate::application::workflow::meta_financial::denied());
        }
        *current = Some(fence);
        Ok(())
    }

    async fn debit_live_on(&self, db: &mut PgConnection) -> AppResult<bool> {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM workflow_mcp_review_debits d
             JOIN company_mcp_connections c ON (c.company_id,c.id,c.revision,c.credential_revision,c.endpoint_url)
                 =(d.discovery_company_id,d.discovery_connection_id,d.discovery_revision,d.discovery_credential_revision,d.endpoint)
             WHERE (d.endpoint,d.credential,d.id,d.origin_turn,d.origin_purpose)=($1,$2,$3,$4,$5)
               AND (c.company_id,c.id,c.revision,c.credential_revision)=($6,$7,$8,$9)
               AND d.closed_at IS NULL AND d.expires_at>clock_timestamp()
               AND c.deleted_at IS NULL AND c.enabled AND c.auth_type='bearer')",
        )
        .bind(self.identity.endpoint.as_str()).bind(self.identity.credential.as_slice()).bind(self.lease)
        .bind(self.turn).bind(self.purpose).bind(self.pin.company).bind(self.pin.connection)
        .bind(self.pin.revision).bind(self.pin.credential_revision)
        .fetch_one(db).await.map_err(Into::into)
    }

    async fn live(&self) -> AppResult<bool> {
        let use_now = self.persistence.mcp_use(&self.request).await?;
        if use_now.approval_required
            || use_now.financial.is_none()
            || use_now.endpoint != self.identity.endpoint
            || use_now.credential_revision != self.pin.credential_revision
        {
            return Ok(false);
        }
        let PreparedAuthentication::ConnectionOwned(Some(token)) = use_now.authentication else {
            return Ok(false);
        };
        if ReviewSessionIdentity::for_bearer(use_now.endpoint, &token).credential
            != self.identity.credential
        {
            return Ok(false);
        }
        let fence = *self.fence.lock().map_err(|_| invalid())?;
        let mut db = self.persistence.pool().acquire().await?;
        if !self.debit_live_on(&mut db).await? {
            return Ok(false);
        }
        match fence {
            Some(fence) => {
                Ok(
                    super::lease::live_window(&mut db, fence, tokio::time::Instant::now())
                        .await?
                        .is_some(),
                )
            }
            None => {
                self.witness
                    .matches_on(&mut db, self.scope, self.financial)
                    .await
            }
        }
    }

    pub(crate) async fn close(&self) -> AppResult<()> {
        review_permits::close(&self.persistence, &self.identity, self.lease, None).await
    }
}

#[async_trait]
impl McpRequestAuthority for DataSessionOwner {
    async fn check(&self) -> McpPreparationResult<()> {
        if self
            .live()
            .await
            .map_err(|_| McpPreparationFailure::Unavailable)?
        {
            Ok(())
        } else {
            Err(McpPreparationFailure::Denied)
        }
    }
}
