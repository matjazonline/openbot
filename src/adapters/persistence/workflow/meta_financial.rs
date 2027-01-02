//! Protected audience checks reuse the current connection and authenticated membership.
use super::{mcp::review_permits, *};
use crate::application::workflow::{
    activation::{ActivationRequest, WorkflowJobId},
    lease::{ProtectedAuthorityBoundary, ProtectedAuthorityDelay, WorkflowFence},
};
use crate::{
    adapters::persistence::credentials::envelope::CredentialContext,
    application::{
        agent::ToolCallOrigin,
        services::mcp_client::{McpPreparationFailure, McpPreparationResult, McpRequestAuthority},
        use_cases::mcp::ReviewDiscoveryPin,
        workflow::{
            actions::{ActionRequest, ActionScope},
            mcp::{ReviewSessionAdmission, ReviewSessionIdentity},
            meta_financial::{ClaimEnrollment, EnrollmentInvite, OutboundAudience, Scope, denied},
        },
    },
    entities::mcp::McpEndpoint,
};
use chrono::{DateTime, TimeDelta, Utc};
use review_permits::authority::{self, Turn};
use secrecy::ExposeSecret;
use sqlx::PgPool;

#[derive(Clone, sqlx::FromRow)]
struct Current {
    id: Uuid,
    authority_connection: Uuid,
    authority_revision: i64,
    credential_revision: i64,
    endpoint_url: String,
    envelope: String,
    scope: sqlx::types::Json<Scope>,
    local_members: sqlx::types::Json<Vec<Uuid>>,
}

const CURRENT: &str = "SELECT s.id,s.authority_connection,s.authority_revision,s.credential_revision,c.endpoint_url,k.envelope,s.scope,s.local_members
    FROM workflow_meta_financial_scopes s
    JOIN company_mcp_connections c ON (c.company_id,c.id,c.revision,c.credential_revision)
        =(s.company_id,s.authority_connection,s.authority_revision,s.credential_revision)
    JOIN company_mcp_credentials k ON (k.company_id,k.connection_id)=(c.company_id,c.id)
    JOIN workflow_bindings b ON (b.company_id,b.id,b.configuration_revision)=(s.company_id,s.binding_id,s.binding_revision)
    WHERE c.enabled AND c.deleted_at IS NULL AND c.auth_type='bearer' AND b.active";

use crate::application::workflow::meta_financial::SCOPE_PARAMETER;

pub(super) fn configured(
    binding: &crate::application::workflow::binding::ConfiguredBinding,
) -> bool {
    binding.params().get(SCOPE_PARAMETER).is_some()
}

pub(super) fn validate_token_configuration(
    binding: &crate::application::workflow::binding::ConfiguredBinding,
) -> AppResult<()> {
    if configured(binding)
        && binding
            .bundle()
            .find_in_tree(|bundle| {
                bundle
                    .compiled()
                    .graph()
                    .definition()
                    .limits
                    .root_budget
                    .tokens()
                    .is_some()
                    .then_some(())
            })
            .is_some()
    {
        return Err(AppError::BadRequest(
            "Protected Meta workflows do not support local token review".into(),
        ));
    }
    Ok(())
}

pub(super) async fn save_on(
    db: &mut PgConnection,
    binding: &crate::application::workflow::binding::ConfiguredBinding,
    actor: WorkflowActor,
) -> AppResult<()> {
    let Some(value) = binding.params().get(SCOPE_PARAMETER) else {
        return Ok(());
    };
    let scope: Scope = serde_json::from_value(value.clone()).map_err(|_| denied())?;
    let company = binding.company_id();
    if scope.audience.actor.member != binding.run_as().user_id() {
        return Err(denied());
    }
    scope.request(company.as_uuid(), binding.run_as().user_id(), None)?;
    super::authority::authorize_company_admin(db, company, actor).await?;
    let readers = scope_members(&scope);
    let members = member_incarnations(&mut *db, company, &readers).await?;
    if members.len() != readers.len() {
        return Err(denied());
    }
    let inserted = sqlx::query("INSERT INTO workflow_meta_financial_scopes(company_id,id,binding_id,binding_revision,
           authority_connection,authority_revision,credential_revision,scope,local_members)
         SELECT c.company_id,$2,$3,$4,c.id,c.revision,c.credential_revision,$6,$7
           FROM company_mcp_connections c
           JOIN company_mcp_credentials k ON (k.company_id,k.connection_id)=(c.company_id,c.id)
          WHERE (c.company_id,c.id)=($1,$5) AND c.enabled AND c.deleted_at IS NULL AND c.auth_type='bearer'")
        .bind(company.as_uuid()).bind(Uuid::new_v4()).bind(binding.id().as_uuid())
        .bind(i64::try_from(binding.revision().get()).map_err(|_| denied())?).bind(scope.connection)
        .bind(sqlx::types::Json(scope)).bind(sqlx::types::Json(members)).execute(db).await?.rows_affected();
    if inserted != 1 {
        return Err(denied());
    }
    Ok(())
}

fn scope_members(scope: &Scope) -> Vec<Uuid> {
    scope
        .audience
        .readers
        .iter()
        .map(|member| member.member)
        .collect()
}

async fn member_incarnations<'e>(
    db: impl sqlx::Executor<'e, Database = Postgres>,
    company: CompanyId,
    users: &[Uuid],
) -> AppResult<Vec<Uuid>> {
    sqlx::query_scalar(
        "SELECT member.id FROM unnest($2::uuid[]) AS actor(id)
         JOIN LATERAL membership_of(actor.id,$1) AS member ON true ORDER BY actor.id",
    )
    .bind(company.as_uuid())
    .bind(users)
    .fetch_all(db)
    .await
    .map_err(Into::into)
}

async fn roster_live(pool: &PgPool, company: CompanyId, current: &Current) -> AppResult<bool> {
    let scope = &current.scope.0;
    if member_incarnations(pool, company, &scope_members(scope)).await? != current.local_members.0 {
        return Ok(false);
    }
    sources_live(pool, company, scope, false).await
}

async fn sources_live<'e>(
    db: impl sqlx::Executor<'e, Database = Postgres>,
    company: CompanyId,
    scope: &Scope,
    lock: bool,
) -> AppResult<bool> {
    let pins: Vec<_> = [
        Some(scope.sources.shop),
        Some(scope.sources.marketing),
        scope.sources.profit,
    ]
    .into_iter()
    .flatten()
    .collect();
    let ids: Vec<_> = pins.iter().map(|pin| pin.connection).collect();
    let query = "SELECT c.id,c.revision,c.credential_revision FROM company_mcp_connections c
         JOIN company_mcp_credentials k ON (k.company_id,k.connection_id)=(c.company_id,c.id)
         WHERE c.company_id=$1 AND c.id=ANY($2) AND c.enabled AND c.auth_type='bearer' AND c.deleted_at IS NULL
         ORDER BY c.id";
    let query = if lock {
        format!("{query} FOR SHARE OF c,k NOWAIT")
    } else {
        query.to_owned()
    };
    let current: Vec<(Uuid, i64, i64)> = sqlx::query_as(&query)
        .bind(company.as_uuid())
        .bind(ids)
        .fetch_all(db)
        .await?;
    Ok(pins.len() == current.len()
        && pins.iter().all(|pin| {
            current
                .iter()
                .any(|&(id, revision, credential)| pin.matches(id, revision, credential))
        }))
}

struct PeerPermit<'a> {
    persistence: &'a PostgresPersistence,
    members: Vec<Uuid>,
    incarnations: Vec<Uuid>,
    company: CompanyId,
    identity: ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    lease: Uuid,
    purpose: PermitRequest,
}

#[async_trait]
impl McpRequestAuthority for PeerPermit<'_> {
    async fn check(&self) -> McpPreparationResult<()> {
        let members = member_incarnations(self.persistence.pool(), self.company, &self.members)
            .await
            .map_err(|_| McpPreparationFailure::Unavailable)?
            == self.incarnations;
        let live =
            review_permits::discovery_live(self.persistence, &self.identity, self.pin, self.lease)
                .await
                .map_err(|_| McpPreparationFailure::Unavailable)?;
        let current = match self.purpose {
            PermitRequest::Discovery | PermitRequest::Request(..) => true,
            PermitRequest::Reserved(turn, purpose) => {
                authority::check_live(self.persistence, &self.identity, turn, purpose)
                    .await
                    .map_err(|_| McpPreparationFailure::Unavailable)?
            }
        };
        if members && live && current {
            Ok(())
        } else {
            Err(McpPreparationFailure::Denied)
        }
    }
}

fn connection(
    persistence: &PostgresPersistence,
    company: CompanyId,
    current: &Current,
) -> AppResult<(
    ReviewSessionIdentity,
    ReviewDiscoveryPin,
    secrecy::SecretString,
)> {
    let token = persistence.credential_cipher()?.open_envelope(
        &CredentialContext::company_mcp_credential(company.as_uuid(), current.authority_connection),
        &current.envelope,
    )?;
    let endpoint = McpEndpoint::try_from(current.endpoint_url.clone()).map_err(|_| denied())?;
    let identity = ReviewSessionIdentity::for_bearer(endpoint, &token);
    let pin = ReviewDiscoveryPin {
        company: company.as_uuid(),
        connection: current.authority_connection,
        revision: current.authority_revision,
        credential_revision: current.credential_revision,
    };
    Ok((identity, pin, token))
}

#[derive(Clone, Copy)]
enum PermitRequest {
    Discovery,
    Request(Uuid, super::meta_financial_http::Purpose),
    Reserved(Turn, i16),
}

#[cfg(test)]
impl PermitRequest {
    fn view_site(
        self,
        run: RunId,
        viewer: Option<Uuid>,
    ) -> Option<super::meta_r51_observation::Discovery> {
        use super::meta_r51_observation::Discovery::{Guard, View};
        match self {
            Self::Discovery => Some(Guard(run.as_uuid(), viewer)),
            Self::Request(_, purpose) => Some(View(run.as_uuid(), viewer, purpose)),
            Self::Reserved(..) => None,
        }
    }
}

async fn check(
    persistence: &PostgresPersistence,
    company: CompanyId,
    current: &Current,
    actor: Uuid,
    viewer: Option<Uuid>,
) -> AppResult<()> {
    check_with(
        persistence,
        company,
        current,
        actor,
        viewer,
        PermitRequest::Discovery,
    )
    .await
}

async fn check_with(
    persistence: &PostgresPersistence,
    company: CompanyId,
    current: &Current,
    actor: Uuid,
    viewer: Option<Uuid>,
    permit_request: PermitRequest,
) -> AppResult<()> {
    let scope = &current.scope.0;
    let request = scope.request(company.as_uuid(), actor, viewer)?;
    if scope.connection != current.authority_connection
        || !roster_live(persistence.pool(), company, current).await?
    {
        return Err(denied());
    }
    let client = persistence.meta_financial_client.get().ok_or_else(denied)?;
    let (identity, pin, token) = connection(persistence, company, current)?;
    let endpoint = identity.endpoint.clone();
    let admission = match permit_request {
        PermitRequest::Discovery if persistence.meta_financial_request.is_some() => {
            return Err(denied());
        }
        PermitRequest::Discovery => {
            review_permits::reserve_discovery(persistence, &identity, pin).await?
        }
        PermitRequest::Request(subject, purpose) => {
            match persistence.meta_financial_request.as_ref() {
                Some(active) => {
                    active
                        .charge(
                            persistence,
                            subject,
                            purpose,
                            &review_permits::request::Position {
                                identity: identity.clone(),
                                scope: current.id,
                                pin,
                            },
                        )
                        .await?
                }
                None => review_permits::reserve_discovery(persistence, &identity, pin).await?,
            }
        }
        PermitRequest::Reserved(turn, purpose) => {
            authority::charge(persistence, &identity, pin, turn, purpose)
                .await?
                .0
        }
    };
    let id = match admission {
        ReviewSessionAdmission::Granted { id, .. } => id,
        ReviewSessionAdmission::Deferred(at) => return Err(AppError::McpPreparationDeferred(at)),
    };
    let permit = PeerPermit {
        persistence,
        members: scope_members(scope),
        incarnations: current.local_members.0.clone(),
        company,
        identity,
        pin,
        lease: id,
        purpose: permit_request,
    };
    let outcome = client
        .check_meta_financial_audience(&endpoint, &token, &scope.native, &request, &permit)
        .await;
    let outcome = match (outcome, permit_request) {
        (Ok(()), PermitRequest::Reserved(turn, purpose))
            if !authority::check_live(persistence, &permit.identity, turn, purpose).await? =>
        {
            Err(denied())
        }
        (outcome, _) => outcome,
    };
    let retry_at = match &outcome {
        Err(AppError::McpPreparationDeferred(until)) => Some(*until),
        _ => None,
    };
    let released = review_permits::close(persistence, &permit.identity, id, retry_at).await;
    outcome?;
    released?;
    let still_current: bool = sqlx::query_scalar(&format!(
        "SELECT EXISTS({CURRENT} AND (s.company_id,s.id)=($1,$2))"
    ))
    .bind(company.as_uuid())
    .bind(current.id)
    .fetch_one(persistence.pool())
    .await?;
    if !still_current || !roster_live(persistence.pool(), company, current).await? {
        return Err(denied());
    }
    Ok(())
}

pub(super) async fn admit(
    persistence: &PostgresPersistence,
    command: &PreparedAdmission,
) -> AppResult<()> {
    let restricted_binding = configured(command.binding());
    if restricted_binding {
        if command.delivery_policy() != crate::application::workflow::DeliveryPolicy::InAppOnly
            || command.history_session().is_some()
        {
            return Err(denied());
        }
        if command
            .binding()
            .bundle()
            .find_in_tree(|bundle| {
                bundle
                    .compiled()
                    .graph()
                    .definition()
                    .steps
                    .values()
                    .any(|step| {
                        !matches!(
                            step.step_type.as_str(),
                            "mcp.call"
                                | "agent.run"
                                | "data.map"
                                | "decision.rule"
                                | "workflow.call"
                                | "flow.repeat"
                        )
                    })
                    .then_some(())
            })
            .is_some()
        {
            return Err(denied());
        }
    }
    if let Some(protection) = command.protection() {
        return protection.confirm_writer().await;
    }
    if restricted_binding {
        return Err(denied());
    }
    if let Some(original) = command.rerun_of()
        && is_restricted(persistence.pool(), command.company_id(), original).await?
    {
        return Err(denied());
    }
    Ok(())
}

#[derive(Clone, PartialEq, sqlx::FromRow)]
struct Candidate {
    financial: Option<Uuid>,
    actor: Uuid,
    state: String,
    deadline: DateTime<Utc>,
    completed: Option<DateTime<Utc>>,
    job_state: String,
    generation: Option<Uuid>,
    lock_expires_at: Option<DateTime<Utc>>,
    exhausted: bool,
    attempt: i32,
    park: Option<Uuid>,
    wait_id: Option<Uuid>,
    wait_until: Option<DateTime<Utc>>,
    retry_at: Option<DateTime<Utc>>,
}

impl Candidate {
    fn position(&self) -> (i32, Option<Uuid>) {
        (self.attempt, self.park)
    }
}

const CANDIDATE: &str = "SELECT r.meta_financial_scope AS financial,r.actor_id AS actor,r.state,r.deadline,
    e.completed_at AS completed,j.status AS job_state,j.execution_generation AS generation,
    j.lock_expires_at,j.retry_count>=j.max_retries AS exhausted,j.attempt_ordinal AS attempt,j.meta_financial_park_attempt AS park,w.id AS wait_id,w.deadline AS wait_until,j.meta_financial_retry_at AS retry_at
    FROM workflow_runs r
    JOIN workflow_executions e ON (e.company_id,e.run_id)=(r.company_id,r.id)
    JOIN background_tasks j ON (j.company_id,j.workflow_execution_id)=(e.company_id,e.id)
    LEFT JOIN workflow_waits w ON (w.company_id,w.run_id,w.execution_id)=(r.company_id,r.id,e.id)
       AND w.state='waiting'
    WHERE (r.company_id,r.id,e.id,j.id)=($1,$2,$3,$4)";

async fn candidate<'e>(
    db: impl sqlx::Executor<'e, Database = Postgres>,
    scope: ActivationRequest,
    locked: bool,
) -> AppResult<Option<Candidate>> {
    let sql = if locked {
        format!("{CANDIDATE} FOR UPDATE OF r,e,j NOWAIT")
    } else {
        CANDIDATE.to_owned()
    };
    sqlx::query_as(&sql)
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(scope.job.0)
        .fetch_optional(db)
        .await
        .map_err(Into::into)
}

#[derive(Clone, Copy)]
enum ActivationCheck {
    Existing,
    LocalPending,
    LocalChildReturn,
    Claim(Uuid),
    Renew(WorkflowFence),
    Complete(WorkflowFence),
}

#[cfg(test)]
impl ActivationCheck {
    fn paid_site(self, scope: ActivationRequest) -> Option<super::meta_r51_observation::Discovery> {
        use super::meta_r51_observation::Discovery::{Completion, Renewal};
        match self {
            Self::Renew(_) => Some(Renewal(scope)),
            Self::Complete(_) => Some(Completion(scope)),
            _ => None,
        }
    }
}

async fn check_start(
    persistence: &PostgresPersistence,
    current: &Current,
    actor: Uuid,
    turn: Turn,
) -> AppResult<()> {
    let (identity, pin, _) = connection(persistence, turn.scope.company, current)?;
    let turn = match authority::reserve(persistence, &identity, pin, turn).await? {
        authority::Admission::Granted(turn) => turn,
        authority::Admission::Deferred(until) => {
            return Err(AppError::McpPreparationDeferred(until));
        }
    };
    let checked = check_with(
        persistence,
        turn.scope.company,
        current,
        actor,
        None,
        PermitRequest::Reserved(turn, 0),
    )
    .await;
    if checked.is_err() {
        authority::finish(persistence, &identity, turn).await?;
    }
    checked
}

struct LocalGuard {
    identity: ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
    turn: Turn,
}

async fn check_local(
    persistence: &PostgresPersistence,
    current: &Current,
    actor: Uuid,
    scope: ActivationRequest,
    position: authority::LocalPosition,
) -> AppResult<Option<Box<LocalGuard>>> {
    if persistence.meta_financial_request.is_some() {
        return Err(denied());
    }
    current
        .scope
        .0
        .request(scope.company.as_uuid(), actor, None)?;
    if !roster_live(persistence.pool(), scope.company, current).await? {
        return Err(denied());
    }
    let (identity, pin, _) = connection(persistence, scope.company, current)?;
    let turn = Turn {
        scope,
        financial: current.id,
        id: Uuid::new_v4(),
        size: 1,
    };
    let turn = match authority::reserve_local(persistence, &identity, pin, turn, position).await? {
        Some(authority::Admission::Granted(turn)) => turn,
        Some(authority::Admission::Deferred(until)) => {
            return Err(AppError::McpPreparationDeferred(until));
        }
        None => return Ok(None),
    };
    let checked = check_with(
        persistence,
        scope.company,
        current,
        actor,
        None,
        PermitRequest::Reserved(turn, 0),
    )
    .await;
    if let Err(error) = checked {
        if matches!(error, AppError::McpPreparationDeferred(_)) {
            authority::rearm(persistence, &identity, turn).await?;
        } else {
            authority::finish(persistence, &identity, turn).await?;
        }
        return Err(error);
    }
    Ok(Some(Box::new(LocalGuard {
        identity,
        pin,
        turn,
    })))
}

pub(super) struct ActivationAuthority {
    candidate: Option<Box<(Candidate, Current)>>,
    local: Option<Box<LocalGuard>>,
}

impl ActivationAuthority {
    pub(super) const UNCHECKED: Self = Self {
        candidate: None,
        local: None,
    };

    fn checked(row: Candidate, current: Current) -> Self {
        Self {
            candidate: Some(Box::new((row, current))),
            local: None,
        }
    }

    pub(super) async fn finish_local(&self, persistence: &PostgresPersistence) {
        if let Some(local) = &self.local
            && authority::finish(persistence, &local.identity, local.turn)
                .await
                .is_err()
        {
            tracing::warn!(
                "An exact local workflow authority turn will expire without an early close"
            );
        }
    }

    pub(super) async fn prepare_wait(
        persistence: &PostgresPersistence,
        scope: ActivationRequest,
    ) -> AppResult<Self> {
        if !is_restricted(persistence.pool(), scope.company, scope.run).await? {
            return Ok(Self::UNCHECKED);
        }
        let ready_child: Option<bool> = sqlx::query_scalar(&format!(
            "SELECT candidate.work='wait' AND EXISTS(
                 SELECT FROM workflow_waits w
                 JOIN workflow_runs child ON (child.company_id,child.id)=(w.company_id,w.child_run_id)
                 WHERE (w.company_id,w.run_id,w.execution_id)=($1,$2,$3)
                   AND w.state='waiting' AND w.reason='child_run'
                   AND child.terminal_wakeup_sequence IS NOT NULL)
             FROM ({}) AS candidate
             WHERE (company_id,run_id,execution_id,job_id)=($1,$2,$3,$4)
               AND work IN ('wait','message_receipt')",
            super::polling::CANDIDATES_SQL,
        ))
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(scope.job.0)
        .fetch_optional(persistence.pool())
        .await?;
        match ready_child {
            Some(true) => {
                Self::prepare_for(persistence, scope, ActivationCheck::LocalChildReturn).await
            }
            Some(false) => Self::prepare(persistence, scope).await,
            None => Ok(Self::UNCHECKED),
        }
    }

    pub(super) async fn prepare_local(
        persistence: &PostgresPersistence,
        scope: ActivationRequest,
    ) -> AppResult<Self> {
        Self::prepare_for(persistence, scope, ActivationCheck::LocalPending).await
    }

    pub(super) async fn prepare(
        persistence: &PostgresPersistence,
        scope: ActivationRequest,
    ) -> AppResult<Self> {
        Self::prepare_for(persistence, scope, ActivationCheck::Existing).await
    }

    pub(super) async fn prepare_claim(
        persistence: &PostgresPersistence,
        scope: ActivationRequest,
        generation: Uuid,
    ) -> AppResult<Self> {
        Self::prepare_for(persistence, scope, ActivationCheck::Claim(generation)).await
    }

    pub(super) async fn prepare_renewal(
        persistence: &PostgresPersistence,
        fence: WorkflowFence,
    ) -> AppResult<Self> {
        Self::prepare_for(persistence, fence.scope, ActivationCheck::Renew(fence)).await
    }

    pub(super) async fn prepare_completion(
        persistence: &PostgresPersistence,
        fence: WorkflowFence,
    ) -> AppResult<Self> {
        Self::prepare_for(persistence, fence.scope, ActivationCheck::Complete(fence)).await
    }

    async fn prepare_for(
        persistence: &PostgresPersistence,
        scope: ActivationRequest,
        purpose: ActivationCheck,
    ) -> AppResult<Self> {
        if !is_restricted(persistence.pool(), scope.company, scope.run).await? {
            return Ok(Self::UNCHECKED);
        }
        let Some(row) = candidate(persistence.pool(), scope, false).await? else {
            return Ok(Self::UNCHECKED);
        };
        let Some(id) = row.financial else {
            return Ok(Self::UNCHECKED);
        };
        let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(persistence.pool())
            .await?;
        if row.deadline <= now
            || row.wait_until.is_some_and(|until| until <= now)
            || row.lock_expires_at.is_some_and(|until| until <= now)
            || (row.job_state == "pending" && row.exhausted)
            || row.retry_at.is_some_and(|retry| retry > now)
            || !matches!(
                row.state.as_str(),
                "queued" | "running" | "waiting" | "succeeded"
            )
        {
            return Ok(Self::UNCHECKED);
        }
        if matches!(purpose, ActivationCheck::Claim(_)) {
            let mut db = persistence.pool().acquire().await?;
            if super::meta_financial_park::ResultWitness::pending(&mut db, scope)
                .await?
                .is_some()
            {
                return Ok(Self::UNCHECKED);
            }
            if super::meta_financial_park::StartWitness::read_on(
                &mut db,
                scope,
                id,
                super::meta_financial_park::Kind::ModelUnentered,
            )
            .await?
            .is_some()
            {
                return Ok(Self::UNCHECKED);
            }
        }
        let current: Option<Current> =
            sqlx::query_as(&format!("{CURRENT} AND (s.company_id,s.id)=($1,$2)"))
                .bind(scope.company.as_uuid())
                .bind(id)
                .fetch_optional(persistence.pool())
                .await?;
        let result = if let Some(current) = &current {
            match purpose {
                ActivationCheck::Claim(id) if row.job_state == "pending" => {
                    let kind = crate::application::workflow::polling::WorkflowPolling::step_kind(
                        persistence,
                        scope,
                    )
                    .await?;
                    let size = match kind.0.as_str() {
                        // Reviewed MCP starts acquire and prepare under their
                        // pending owner. A raw claim must not debit its lane.
                        "mcp.call" => return Ok(Self::UNCHECKED),
                        kind if crate::application::workflow::registry::ModelStep::of(kind)
                            .is_some() =>
                        {
                            4
                        }
                        _ => return Err(denied()),
                    };
                    let turn = Turn {
                        scope,
                        financial: current.id,
                        id,
                        size,
                    };
                    check_start(persistence, current, row.actor, turn)
                        .await
                        .map(|()| None)
                }
                ActivationCheck::LocalPending | ActivationCheck::LocalChildReturn => {
                    let child_wait = match purpose {
                        ActivationCheck::LocalPending if row.wait_id.is_none() => None,
                        ActivationCheck::LocalChildReturn if row.wait_id.is_some() => row.wait_id,
                        _ => return Ok(Self::UNCHECKED),
                    };
                    let position = authority::LocalPosition {
                        ordinal: row.attempt,
                        park: row.park,
                        child_wait,
                    };
                    match check_local(persistence, current, row.actor, scope, position).await {
                        Ok(Some(local)) => Ok(Some(local)),
                        Ok(None) => return Ok(Self::UNCHECKED),
                        Err(error) => Err(error),
                    }
                }
                _ => {
                    let checked = check(persistence, scope.company, current, row.actor, None);
                    #[cfg(test)]
                    let checked = super::meta_r51_observation::maybe_discovery(
                        purpose.paid_site(scope),
                        checked,
                    );
                    checked.await.map(|()| None)
                }
            }
        } else {
            Err(denied())
        };
        match (result, current) {
            (Ok(local), Some(current)) => Ok(Self {
                candidate: Some(Box::new((row, current))),
                local,
            }),
            (Err(AppError::Forbidden(_)), _) => {
                defer_activation(
                    persistence,
                    scope,
                    id,
                    row.position(),
                    now + TimeDelta::seconds(5),
                )
                .await?;
                Ok(Self::UNCHECKED)
            }
            (Err(AppError::McpPreparationDeferred(until)), _current) => {
                let owned = match purpose {
                    ActivationCheck::Complete(fence) => {
                        Some((fence, ProtectedAuthorityBoundary::Completion))
                    }
                    ActivationCheck::Renew(fence) => {
                        Some((fence, ProtectedAuthorityBoundary::Renewal))
                    }
                    _ => None,
                };
                if let Some((fence, boundary)) = owned
                    && row.generation == Some(fence.generation.0)
                    && row.attempt == fence.attempt.0
                {
                    return Err(protected_delay(id, boundary, until));
                }
                #[cfg(test)]
                if matches!(
                    purpose,
                    ActivationCheck::Existing
                        | ActivationCheck::LocalPending
                        | ActivationCheck::LocalChildReturn
                ) && let Some(current) = &_current
                {
                    fixture_discovery_observation::stage(
                        persistence,
                        current,
                        scope,
                        row.position(),
                        row.deadline,
                        until,
                        !matches!(purpose, ActivationCheck::Existing),
                    );
                }
                defer_activation(persistence, scope, id, row.position(), until).await?;
                Ok(Self::UNCHECKED)
            }
            (Err(error), _) => Err(error),
            (Ok(_), None) => Err(denied()),
        }
    }

    /// The caller already owns its standard pre-run locks. Consume only this
    /// checked candidate, with all local pins locked through its transaction.
    pub(super) async fn permits_on(
        &self,
        db: &mut PgConnection,
        scope: ActivationRequest,
    ) -> AppResult<bool> {
        let financial: Option<Uuid> = sqlx::query_scalar(
            "SELECT meta_financial_scope FROM workflow_runs WHERE (company_id,id)=($1,$2)",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .fetch_optional(&mut *db)
        .await?
        .flatten();
        if financial.is_none() {
            return Ok(self.candidate.is_none());
        }
        let Some(row) = candidate(&mut *db, scope, false).await? else {
            return Ok(false);
        };
        let Some((observed, expected)) = self.candidate.as_deref() else {
            return Ok(false);
        };
        if &row != observed {
            return Ok(false);
        }
        super::lease::lock_lease_company_on(db, scope.company).await?;
        let Some(locked) = candidate(&mut *db, scope, true).await? else {
            return Ok(false);
        };
        if &locked != observed {
            return Ok(false);
        }
        let Some(current) = current_on(db, scope.company, expected.id).await? else {
            return Ok(false);
        };
        if let Some(local) = &self.local
            && !authority::local_check_on(db, &local.identity, local.pin, local.turn).await?
        {
            return Ok(false);
        }
        let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(&mut *db)
            .await?;
        Ok(current.authority_revision == expected.authority_revision
            && current.credential_revision == expected.credential_revision
            && current.authority_connection == expected.authority_connection
            && current.local_members.0 == expected.local_members.0
            && locked.deadline > now
            && locked.wait_until.is_none_or(|until| until > now)
            && locked.lock_expires_at.is_none_or(|until| until > now))
    }
}

/// Frozen audience owner for a start, before a processing attempt exists.
pub(super) struct PendingAuthority {
    scope: ActivationRequest,
    row: Candidate,
    current: Current,
}

impl PendingAuthority {
    pub(super) async fn load(
        persistence: &PostgresPersistence,
        scope: ActivationRequest,
    ) -> AppResult<Option<Self>> {
        let Some(row) = candidate(persistence.pool(), scope, false).await? else {
            return Ok(None);
        };
        let Some(financial) = row.financial else {
            return Ok(None);
        };
        if row.job_state != "pending" {
            return Ok(None);
        }
        let current: Option<Current> =
            sqlx::query_as(&format!("{CURRENT} AND (s.company_id,s.id)=($1,$2)"))
                .bind(scope.company.as_uuid())
                .bind(financial)
                .fetch_optional(persistence.pool())
                .await?;
        if let Some(current) = current
            && roster_live(persistence.pool(), scope.company, &current).await?
        {
            return Ok(Some(Self {
                scope,
                row,
                current,
            }));
        }
        defer_activation(
            persistence,
            scope,
            financial,
            row.position(),
            Utc::now() + TimeDelta::seconds(5),
        )
        .await?;
        Ok(None)
    }

    pub(super) fn position(&self) -> (i32, Option<Uuid>) {
        self.row.position()
    }

    pub(super) async fn defer_unavailable(
        &self,
        persistence: &PostgresPersistence,
    ) -> AppResult<()> {
        defer_activation(
            persistence,
            self.scope,
            self.current.id,
            self.position(),
            Utc::now() + TimeDelta::seconds(5),
        )
        .await
    }

    pub(super) fn financial(&self) -> Uuid {
        self.current.id
    }

    pub(super) fn identity(
        &self,
        persistence: &PostgresPersistence,
    ) -> AppResult<(ReviewSessionIdentity, ReviewDiscoveryPin)> {
        let (identity, pin, _) = connection(persistence, self.scope.company, &self.current)?;
        Ok((identity, pin))
    }

    pub(super) async fn check(
        &self,
        persistence: &PostgresPersistence,
        turn: Turn,
        purpose: i16,
    ) -> AppResult<()> {
        if turn.scope != self.scope
            || turn.financial != self.current.id
            || !candidate(persistence.pool(), self.scope, false)
                .await?
                .is_some_and(|row| {
                    row.job_state == "pending"
                        && row.financial == Some(turn.financial)
                        && row.position() == self.position()
                })
        {
            return Err(denied());
        }
        check_with(
            persistence,
            self.scope.company,
            &self.current,
            self.row.actor,
            None,
            PermitRequest::Reserved(turn, purpose),
        )
        .await
    }

    pub(super) fn checked(&self) -> ActivationAuthority {
        ActivationAuthority::checked(self.row.clone(), self.current.clone())
    }
}

async fn current_on(
    db: &mut PgConnection,
    company: CompanyId,
    id: Uuid,
) -> AppResult<Option<Current>> {
    let current: Option<Current> = sqlx::query_as(&format!(
        "{CURRENT} AND (s.company_id,s.id)=($1,$2) FOR SHARE OF s,b,c,k NOWAIT",
    ))
    .bind(company.as_uuid())
    .bind(id)
    .fetch_optional(&mut *db)
    .await?;
    let Some(current) = current else {
        return Ok(None);
    };
    if !sources_live(&mut *db, company, &current.scope.0, true).await? {
        return Ok(None);
    }
    let members: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM department_members WHERE company_id=$1 AND id=ANY($2)
         ORDER BY id FOR SHARE NOWAIT",
    )
    .bind(company.as_uuid())
    .bind(&current.local_members.0)
    .fetch_all(&mut *db)
    .await?;
    if members.len() != current.local_members.0.len()
        || member_incarnations(db, company, &scope_members(&current.scope.0)).await?
            != current.local_members.0
    {
        return Ok(None);
    }
    Ok(Some(current))
}

pub(super) async fn local_live_read(
    db: &mut PgConnection,
    company: CompanyId,
    id: Uuid,
) -> AppResult<bool> {
    let current: Option<Current> =
        sqlx::query_as(&format!("{CURRENT} AND (s.company_id,s.id)=($1,$2)"))
            .bind(company.as_uuid())
            .bind(id)
            .fetch_optional(&mut *db)
            .await?;
    let Some(current) = current else {
        return Ok(false);
    };
    let scope = &current.scope.0;
    if member_incarnations(&mut *db, company, &scope_members(scope)).await?
        != current.local_members.0
    {
        return Ok(false);
    }
    sources_live(db, company, scope, false).await
}

pub(super) async fn local_live_on(
    db: &mut PgConnection,
    company: CompanyId,
    id: Uuid,
) -> AppResult<bool> {
    Ok(current_on(db, company, id).await?.is_some())
}

pub(super) async fn defer_activation(
    persistence: &PostgresPersistence,
    scope: ActivationRequest,
    financial: Uuid,
    position: (i32, Option<Uuid>),
    until: DateTime<Utc>,
) -> AppResult<()> {
    defer_activation_on(persistence.pool(), scope, financial, position, until)
        .await
        .map(drop)
}

pub(super) async fn defer_activation_on<'e>(
    db: impl sqlx::Executor<'e, Database = Postgres>,
    scope: ActivationRequest,
    financial: Uuid,
    position: (i32, Option<Uuid>),
    until: DateTime<Utc>,
) -> AppResult<bool> {
    let sql = "UPDATE background_tasks j SET meta_financial_retry_at=least(r.deadline,
            greatest(j.meta_financial_retry_at,$6,clock_timestamp()+interval '1 second'))
         FROM workflow_runs r JOIN workflow_executions e ON (e.company_id,e.run_id)=(r.company_id,r.id)
         WHERE (r.company_id,r.id,e.id,j.id,r.meta_financial_scope)=($1,$2,$3,$4,$5)
           AND (j.company_id,j.workflow_execution_id)=(e.company_id,e.id)
           AND j.attempt_ordinal=$7 AND j.meta_financial_park_attempt IS NOT DISTINCT FROM $8
           AND (j.status='pending' OR (j.status='completed' AND EXISTS (
               SELECT 1 FROM workflow_waits wait
               WHERE (wait.company_id,wait.run_id,wait.execution_id)=(r.company_id,r.id,e.id)
                 AND wait.state='waiting' AND wait.deadline>clock_timestamp()
           ))) AND e.completed_at IS NULL
           AND r.state IN ('queued','running','waiting') AND r.deadline>clock_timestamp()
           AND NOT EXISTS (SELECT FROM workflow_mcp_review_tickets q
               WHERE q.authority_job_id=j.id AND q.company_id=j.company_id
                 AND q.authority_scope_id=$5 AND q.turn_expires_at>clock_timestamp())";
    #[cfg(test)]
    let statement = format!("{sql} RETURNING j.meta_financial_retry_at");
    #[cfg(test)]
    let sql = statement.as_str();
    let update = sqlx::query(sql)
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(scope.job.0)
        .bind(financial)
        .bind(until)
        .bind(position.0)
        .bind(position.1);
    #[cfg(not(test))]
    return Ok(update.execute(db).await?.rows_affected() == 1);
    #[cfg(test)]
    {
        use sqlx::Row as _;
        let updated = update.fetch_all(db).await?;
        let saved = match updated.as_slice() {
            [row] => Some(row.try_get("meta_financial_retry_at")?),
            _ => None,
        };
        fixture_discovery_observation::persist(scope, financial, position, until, saved);
        Ok(saved.is_some())
    }
}

fn protected_delay(
    scope: Uuid,
    boundary: ProtectedAuthorityBoundary,
    until: DateTime<Utc>,
) -> AppError {
    AppError::ProtectedAuthorityDeferred(ProtectedAuthorityDelay {
        scope,
        boundary,
        until,
    })
}

pub(super) async fn guard_io(
    persistence: &PostgresPersistence,
    fence: WorkflowFence,
    boundary: ProtectedAuthorityBoundary,
) -> AppResult<Option<Uuid>> {
    let scope = fence.scope;
    let Some(row) = candidate(persistence.pool(), scope, false).await? else {
        return Err(denied());
    };
    let Some(id) = row.financial else {
        return Ok(None);
    };
    if row.job_state != "processing"
        || row.generation != Some(fence.generation.0)
        || row.attempt != fence.attempt.0
    {
        return Err(denied());
    }
    let current: Current = sqlx::query_as(&format!("{CURRENT} AND (s.company_id,s.id)=($1,$2)"))
        .bind(scope.company.as_uuid())
        .bind(id)
        .fetch_optional(persistence.pool())
        .await?
        .ok_or_else(denied)?;
    use ProtectedAuthorityBoundary::*;
    let paid_prior_model_turn = if boundary == ModelEntry {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM task_harness_runs h
             JOIN model_usage_calls u ON (u.company_id,u.run_id,u.execution_id,u.task_id)=
                 (h.company_id,h.workflow_run_id,h.workflow_execution_id,h.task_id)
             WHERE (h.company_id,h.workflow_run_id,h.workflow_execution_id,h.task_id,h.workflow_generation)=($1,$2,$3,$4,$5)
               AND h.model_request_id IS NULL AND u.settled_at IS NOT NULL)",
        ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
            .bind(scope.job.0).bind(fence.generation.0).fetch_one(persistence.pool()).await?
    } else {
        false
    };
    let (permit, last) = match boundary {
        ModelEntry if paid_prior_model_turn => (PermitRequest::Discovery, false),
        ActionEntry => (
            PermitRequest::Reserved(
                Turn {
                    scope,
                    financial: id,
                    id: fence.generation.0,
                    size: 2,
                },
                1,
            ),
            true,
        ),
        ModelPreparation => (
            PermitRequest::Reserved(
                Turn {
                    scope,
                    financial: id,
                    id: fence.generation.0,
                    size: 4,
                },
                1,
            ),
            false,
        ),
        ModelReady => (
            PermitRequest::Reserved(
                Turn {
                    scope,
                    financial: id,
                    id: fence.generation.0,
                    size: 4,
                },
                2,
            ),
            false,
        ),
        ModelEntry => (
            PermitRequest::Reserved(
                Turn {
                    scope,
                    financial: id,
                    id: fence.generation.0,
                    size: 4,
                },
                3,
            ),
            true,
        ),
        ActionResult | ModelResult | Renewal | Completion => (PermitRequest::Discovery, false),
    };
    let checked = check_with(
        persistence,
        scope.company,
        &current,
        row.actor,
        None,
        permit,
    );
    #[cfg(test)]
    let checked = super::meta_r51_observation::discovery(
        super::meta_r51_observation::Discovery::Io(scope, boundary),
        checked,
    );
    let result = checked.await;
    if let PermitRequest::Reserved(turn, _) = permit
        && (last || result.is_err())
    {
        let (identity, _, _) = connection(persistence, scope.company, &current)?;
        authority::finish(persistence, &identity, turn).await?;
    }
    match result {
        Err(AppError::McpPreparationDeferred(until)) => Err(protected_delay(id, boundary, until)),
        result => result.map(|()| Some(id)),
    }
}

pub(in crate::adapters::persistence) async fn guard_run(
    persistence: &PostgresPersistence,
    company: CompanyId,
    run: RunId,
    viewer: Option<Uuid>,
    replay_actor: Option<Uuid>,
) -> AppResult<Option<Uuid>> {
    guard_run_with(
        persistence,
        company,
        run,
        viewer,
        replay_actor,
        PermitRequest::Discovery,
    )
    .await
}

pub(super) async fn guard_review_assembly(
    persistence: &PostgresPersistence,
    company: CompanyId,
    run: RunId,
    actor: Uuid,
) -> AppResult<()> {
    guard_run_with(
        persistence,
        company,
        run,
        Some(actor),
        Some(actor),
        PermitRequest::Request(
            run.as_uuid(),
            super::meta_financial_http::Purpose::ReadReviewAssembly,
        ),
    )
    .await?;
    Ok(())
}

pub(super) async fn guard_request(
    persistence: &PostgresPersistence,
    company: CompanyId,
    run: RunId,
    viewer: Uuid,
    purpose: super::meta_financial_http::Purpose,
) -> AppResult<Option<Uuid>> {
    guard_run_with(
        persistence,
        company,
        run,
        Some(viewer),
        None,
        PermitRequest::Request(run.as_uuid(), purpose),
    )
    .await
}

async fn selected_run_scope(
    persistence: &PostgresPersistence,
    company: CompanyId,
    run: RunId,
) -> AppResult<Option<(Uuid, Uuid)>> {
    let metadata: Option<(bool, Option<Uuid>, Uuid)> = sqlx::query_as(
        "SELECT requires_meta_financial_scope,meta_financial_scope,actor_id FROM workflow_runs
         WHERE (company_id,id)=($1,$2)",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_optional(persistence.pool())
    .await?;
    match metadata {
        Some((_, Some(scope), actor)) => Ok(Some((scope, actor))),
        Some((false, None, _)) | None => Ok(None),
        _ => Err(denied()),
    }
}

async fn guard_run_with(
    persistence: &PostgresPersistence,
    company: CompanyId,
    run: RunId,
    viewer: Option<Uuid>,
    replay_actor: Option<Uuid>,
    permit: PermitRequest,
) -> AppResult<Option<Uuid>> {
    let Some((id, actor)) = selected_run_scope(persistence, company, run).await? else {
        return Ok(None);
    };
    if replay_actor.is_some_and(|replayer| replayer != actor) {
        return Err(denied());
    }
    let current = request_current(persistence, company, id).await?;
    #[cfg(test)]
    let site = permit.view_site(run, viewer);
    let checked = check_with(persistence, company, &current, actor, viewer, permit);
    #[cfg(test)]
    let checked = super::meta_r51_observation::maybe_discovery(site, checked);
    checked.await?;
    Ok(Some(id))
}

async fn request_current(
    persistence: &PostgresPersistence,
    company: CompanyId,
    id: Uuid,
) -> AppResult<Current> {
    sqlx::query_as(&format!("{CURRENT} AND (s.company_id,s.id)=($1,$2)"))
        .bind(company.as_uuid())
        .bind(id)
        .fetch_optional(persistence.pool())
        .await?
        .ok_or_else(denied)
}

pub(super) async fn request_scope(
    persistence: &PostgresPersistence,
    company: CompanyId,
    run: RunId,
    viewer: Option<Uuid>,
) -> AppResult<Option<super::meta_financial_http::ScopePin>> {
    let Some((id, actor)) = selected_run_scope(persistence, company, run).await? else {
        return Ok(None);
    };
    let current = request_current(persistence, company, id).await?;
    current.scope.0.request(company.as_uuid(), actor, viewer)?;
    if !roster_live(persistence.pool(), company, &current).await? {
        return Err(denied());
    }
    let (identity, pin, _) = connection(persistence, company, &current)?;
    Ok(Some(super::meta_financial_http::ScopePin {
        id,
        identity,
        pin,
        marketing: Some(current.scope.0.sources.marketing),
    }))
}

pub(super) async fn binding_request_scope(
    persistence: &PostgresPersistence,
    company: CompanyId,
    id: Uuid,
    actor: Uuid,
) -> AppResult<super::meta_financial_http::ScopePin> {
    let current = request_current(persistence, company, id).await?;
    current.scope.0.request(company.as_uuid(), actor, None)?;
    if !roster_live(persistence.pool(), company, &current).await? {
        return Err(denied());
    }
    let (identity, pin, _) = connection(persistence, company, &current)?;
    Ok(super::meta_financial_http::ScopePin {
        id,
        identity,
        pin,
        marketing: Some(current.scope.0.sources.marketing),
    })
}

pub(super) async fn guard_binding_request(
    persistence: &PostgresPersistence,
    company: CompanyId,
    scope: Uuid,
    binding: Uuid,
    actor: Uuid,
    purpose: super::meta_financial_http::Purpose,
) -> AppResult<()> {
    let current = request_current(persistence, company, scope).await?;
    check_with(
        persistence,
        company,
        &current,
        actor,
        None,
        PermitRequest::Request(binding, purpose),
    )
    .await
}

pub(super) async fn guard_rerun_request(
    persistence: &PostgresPersistence,
    company: CompanyId,
    run: RunId,
    actor: Uuid,
) -> AppResult<()> {
    guard_run_with(
        persistence,
        company,
        run,
        None,
        Some(actor),
        PermitRequest::Request(
            run.as_uuid(),
            super::meta_financial_http::Purpose::RerunOriginal,
        ),
    )
    .await?;
    Ok(())
}

pub(super) async fn receipt_admission(
    persistence: &PostgresPersistence,
    company: CompanyId,
    run: RunId,
    identity: &ReviewSessionIdentity,
    pin: ReviewDiscoveryPin,
) -> AppResult<ReviewSessionAdmission> {
    let Some(active) = persistence.meta_financial_request.as_ref() else {
        return review_permits::reserve_discovery(persistence, identity, pin).await;
    };
    let Some((scope, _)) = selected_run_scope(persistence, company, run).await? else {
        return review_permits::reserve_discovery(persistence, identity, pin).await;
    };
    active
        .charge(
            persistence,
            run.as_uuid(),
            super::meta_financial_http::Purpose::ReceiptLookup,
            &review_permits::request::Position {
                identity: identity.clone(),
                scope,
                pin,
            },
        )
        .await
}

pub(crate) async fn is_restricted<'e>(
    db: impl sqlx::Executor<'e, Database = Postgres>,
    company: CompanyId,
    run: RunId,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM workflow_runs
        WHERE (company_id,id)=($1,$2) AND (requires_meta_financial_scope OR meta_financial_scope IS NOT NULL))",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(db)
    .await?)
}

/// A classified action with a discordant execution or job cannot use ordinary approval.
pub(super) async fn restricted_action_on(
    db: &mut PgConnection,
    scope: ActionScope,
    job: Option<WorkflowJobId>,
) -> AppResult<bool> {
    let classification: Option<(bool, bool)> = sqlx::query_as(
        "SELECT workflow_meta_financial_budget(run.company_id,run.id),
         EXISTS(SELECT FROM workflow_executions AS execution
          WHERE (execution.company_id,execution.run_id,execution.id)=(run.company_id,run.id,$3)
           AND ($4::uuid IS NULL OR EXISTS(SELECT FROM background_tasks AS job
            WHERE (job.company_id,job.workflow_execution_id,job.id)=(execution.company_id,execution.id,$4))))
         FROM workflow_runs AS run WHERE (run.company_id,run.id)=($1,$2)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(job.map(|id| id.0))
    .fetch_optional(db)
    .await?;
    match classification {
        Some((true, false)) => Err(denied()),
        Some((true, true)) => Ok(true),
        _ => Ok(false),
    }
}

pub(super) async fn for_action(
    persistence: &PostgresPersistence,
    request: &ActionRequest,
    connection: Uuid,
    endpoint: &McpEndpoint,
    revision: i64,
    credential_revision: i64,
) -> AppResult<Option<OutboundAudience>> {
    let company = request.scope.company;
    let protected: Option<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT meta_financial_scope,actor_id FROM workflow_runs
         WHERE (company_id,id)=($1,$2) AND meta_financial_scope IS NOT NULL",
    )
    .bind(company.as_uuid())
    .bind(request.scope.run.as_uuid())
    .fetch_optional(persistence.pool())
    .await?;
    let Some((id, actor)) = protected else {
        return Ok(None);
    };
    if actor != request.context.actor || !matches!(request.context.origin, ToolCallOrigin::Workflow)
    {
        return Err(denied());
    }
    let current: Current = sqlx::query_as(&format!("{CURRENT} AND (s.company_id,s.id)=($1,$2)"))
        .bind(company.as_uuid())
        .bind(id)
        .fetch_optional(persistence.pool())
        .await?
        .ok_or_else(denied)?;
    let scope = &current.scope.0;
    let (source, path) = scope
        .sources
        .for_tool(request.operation_key.as_str())
        .ok_or_else(denied)?;
    let data = url::Url::parse(endpoint.as_str()).map_err(|_| denied())?;
    let authority = url::Url::parse(&current.endpoint_url).map_err(|_| denied())?;
    if !source.matches(connection, revision, credential_revision)
        || data.path() != path
        || data.query().is_some()
        || data.origin() != authority.origin()
        || !roster_live(persistence.pool(), company, &current).await?
    {
        return Err(denied());
    }
    if matches!(
        request.operation_key.as_str(),
        "propose_publish_variant" | "get_publication_attempt"
    ) && crate::application::workflow::meta_publication::expected_store(&request.arguments)?
        != scope.native.store
    {
        return Err(denied());
    }
    let check = scope.request(company.as_uuid(), actor, None)?;
    let token = persistence.credential_cipher()?.open_envelope(
        &CredentialContext::company_mcp_credential(company.as_uuid(), current.authority_connection),
        &current.envelope,
    )?;
    Ok(Some(OutboundAudience {
        native: scope.native.clone(),
        site: scope.site,
        check,
        token,
    }))
}

pub(super) fn model_allowed(agent: Uuid, provider: &str) -> bool {
    #[cfg(test)]
    {
        provider == crate::services::test_support::SCRIPTED_PROVIDER
            && crate::services::test_support::scripted_agent_base_url(agent).is_some()
    }
    #[cfg(not(test))]
    {
        let _ = (agent, provider);
        false
    }
}

pub(crate) async fn accept_invite(
    persistence: &PostgresPersistence,
    company: CompanyId,
    actor: WorkflowActor,
    invite: EnrollmentInvite,
) -> AppResult<()> {
    let raw_claim = invite.claim.expose_secret();
    if raw_claim.is_empty()
        || raw_claim.len() > 128
        || invite.enrollment.is_nil()
        || invite.installation.is_nil()
    {
        return Err(denied());
    }
    let member = actor.user_id();
    if member_incarnations(persistence.pool(), company, &[member])
        .await?
        .len()
        != 1
    {
        return Err(denied());
    }
    let (endpoint, revision, credential_revision, envelope): (String, i64, i64, String) = sqlx::query_as(
        "SELECT c.endpoint_url,c.revision,c.credential_revision,k.envelope
           FROM company_mcp_connections c
           JOIN company_mcp_credentials k ON (k.company_id,k.connection_id)=(c.company_id,c.id)
          WHERE (c.company_id,c.id)=($1,$2) AND c.enabled AND c.deleted_at IS NULL AND c.auth_type='bearer'",
    ).bind(company.as_uuid()).bind(invite.connection).fetch_optional(persistence.pool()).await?.ok_or_else(denied)?;
    let endpoint = McpEndpoint::try_from(endpoint).map_err(|_| denied())?;
    let token = persistence.credential_cipher()?.open_envelope(
        &CredentialContext::company_mcp_credential(company.as_uuid(), invite.connection),
        &envelope,
    )?;
    let identity = ReviewSessionIdentity::for_bearer(endpoint.clone(), &token);
    let pin = ReviewDiscoveryPin {
        company: company.as_uuid(),
        connection: invite.connection,
        revision,
        credential_revision,
    };
    let client = persistence.meta_financial_client.get().ok_or_else(denied)?;
    let ReviewSessionAdmission::Granted { id, .. } =
        review_permits::reserve_discovery(persistence, &identity, pin).await?
    else {
        return Err(denied());
    };
    let members = vec![member];
    let incarnations = member_incarnations(persistence.pool(), company, &members).await?;
    if incarnations.len() != members.len() {
        review_permits::close(persistence, &identity, id, None).await?;
        return Err(denied());
    }
    let permit = PeerPermit {
        persistence,
        members,
        incarnations,
        company,
        identity,
        pin,
        lease: id,
        purpose: PermitRequest::Discovery,
    };
    let claim = ClaimEnrollment {
        installation: invite.installation,
        company: company.as_uuid(),
        enrollment: invite.enrollment,
        member,
        claim: raw_claim,
    };
    let result = client
        .claim_meta_financial_enrollment(&endpoint, &token, &claim, &permit)
        .await;
    let released = review_permits::close(persistence, &permit.identity, id, None).await;
    result?;
    released
}

pub(super) struct ResultTurn {
    authority: ActivationAuthority,
    turn: Turn,
    identity: ReviewSessionIdentity,
}

pub(super) enum ResultTurnAdmission {
    Held(Box<ResultTurn>),
    Deferred,
}

impl ResultTurn {
    pub(super) async fn admit(
        persistence: &PostgresPersistence,
        scope: ActivationRequest,
        financial_scope: Uuid,
        position: (i32, Option<Uuid>),
        size: i16,
    ) -> AppResult<ResultTurnAdmission> {
        let Some(row) = candidate(persistence.pool(), scope, false).await? else {
            return Ok(ResultTurnAdmission::Deferred);
        };
        if row.financial != Some(financial_scope) {
            return Err(denied());
        }
        let id = financial_scope;
        let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(persistence.pool())
            .await?;
        if row.job_state != "pending"
            || row.position() != position
            || row.completed.is_some()
            || row.deadline <= now
            || row.exhausted
            || row.retry_at.is_some_and(|at| at > now)
            || !matches!(row.state.as_str(), "queued" | "running")
        {
            return Ok(ResultTurnAdmission::Deferred);
        }
        let current: Current =
            sqlx::query_as(&format!("{CURRENT} AND (s.company_id,s.id)=($1,$2)"))
                .bind(scope.company.as_uuid())
                .bind(id)
                .fetch_optional(persistence.pool())
                .await?
                .ok_or_else(denied)?;
        let (identity, pin, _) = connection(persistence, scope.company, &current)?;
        let turn = Turn {
            scope,
            financial: id,
            id: Uuid::new_v4(),
            size,
        };
        match authority::reserve(persistence, &identity, pin, turn).await? {
            authority::Admission::Granted(turn) => Ok(ResultTurnAdmission::Held(Box::new(Self {
                authority: ActivationAuthority::checked(row, current),
                turn,
                identity,
            }))),
            authority::Admission::Deferred(until) => {
                defer_activation(persistence, scope, id, row.position(), until).await?;
                Ok(ResultTurnAdmission::Deferred)
            }
        }
    }

    pub(super) fn id(&self) -> Uuid {
        self.turn.id
    }

    pub(super) fn activation(&self) -> &ActivationAuthority {
        &self.authority
    }

    pub(super) async fn check(
        &self,
        persistence: &PostgresPersistence,
        purpose: i16,
    ) -> AppResult<()> {
        let (row, current) = self.authority.candidate.as_deref().ok_or_else(denied)?;
        check_with(
            persistence,
            self.turn.scope.company,
            current,
            row.actor,
            None,
            PermitRequest::Reserved(self.turn, purpose),
        )
        .await
    }

    pub(super) async fn valid_on(&self, db: &mut PgConnection) -> AppResult<bool> {
        let scope = self.turn.scope;
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM workflow_mcp_review_tickets
             WHERE (endpoint,credential,company_id,run_id,execution_id,authority_job_id,turn_id)=($1,$2,$3,$4,$5,$6,$7)
               AND turn_expires_at>clock_timestamp() AND authority_used=authority_size FOR SHARE)",
        ).bind(self.identity.endpoint.as_str()).bind(self.identity.credential.as_slice())
            .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
            .bind(scope.job.0).bind(self.turn.id).fetch_one(db).await.map_err(Into::into)
    }

    pub(super) async fn completion_on(
        &self,
        db: &mut PgConnection,
    ) -> AppResult<ActivationAuthority> {
        let scope = self.turn.scope;
        let row = candidate(&mut *db, scope, false)
            .await?
            .ok_or_else(denied)?;
        let (_, expected) = self.authority.candidate.as_deref().ok_or_else(denied)?;
        if row.generation != Some(self.turn.id)
            || row.financial != Some(expected.id)
            || row.job_state != "processing"
            || !self.valid_on(&mut *db).await?
        {
            return Err(denied());
        }
        let current = current_on(db, scope.company, expected.id)
            .await?
            .ok_or_else(denied)?;
        if current.authority_revision != expected.authority_revision
            || current.credential_revision != expected.credential_revision
            || current.authority_connection != expected.authority_connection
            || current.local_members.0 != expected.local_members.0
        {
            return Err(denied());
        }
        Ok(ActivationAuthority::checked(row, current))
    }

    pub(super) async fn close(
        &self,
        persistence: &PostgresPersistence,
        retry: Option<DateTime<Utc>>,
    ) -> AppResult<()> {
        authority::finish(persistence, &self.identity, self.turn).await?;
        if let Some(until) = retry {
            let (row, _) = self.authority.candidate.as_deref().ok_or_else(denied)?;
            defer_activation(
                persistence,
                self.turn.scope,
                self.turn.financial,
                row.position(),
                until,
            )
            .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) mod fixture_discovery_observation {
    //! Report saved activation retries to the test that ran the worker.

    use super::*;
    use std::{cell::RefCell, future::Future};

    #[derive(Clone)]
    pub(in crate::adapters::persistence::workflow) struct DiscoveryWait {
        pub scope: ActivationRequest,
        pub position: (i32, Option<Uuid>),
        pub due: DateTime<Utc>,
        pub identity: ReviewSessionIdentity,
        pub local: bool,
        financial: Uuid,
        pin: ReviewDiscoveryPin,
    }

    impl DiscoveryWait {
        pub(in crate::adapters::persistence::workflow) fn matches(
            &self,
            company: CompanyId,
            job: Uuid,
            position: (i32, Option<Uuid>),
            due: DateTime<Utc>,
        ) -> bool {
            (
                self.scope.company,
                self.scope.job.0,
                self.position,
                self.due,
            ) == (company, job, position, due)
        }

        pub(in crate::adapters::persistence::workflow) async fn current_on(
            &self,
            db: &mut sqlx::PgConnection,
            root: RunId,
        ) -> AppResult<bool> {
            sqlx::query_scalar(&format!(
                "SELECT EXISTS({CURRENT} AND (s.company_id,s.id,s.authority_connection,s.authority_revision,s.credential_revision)
                 =($1,$2,$3,$4,$5)) AND EXISTS(
                     SELECT FROM workflow_runs r
                     JOIN workflow_executions e ON (e.company_id,e.run_id)=(r.company_id,r.id)
                     JOIN background_tasks j ON (j.company_id,j.workflow_execution_id)=(e.company_id,e.id)
                     WHERE (r.company_id,r.id,r.lineage_root_run_id,e.id,j.id,r.meta_financial_scope)=($1,$6,$7,$8,$9,$2)
                       AND j.attempt_ordinal=$10 AND j.meta_financial_park_attempt IS NOT DISTINCT FROM $11
                       AND j.meta_financial_retry_at=$12 AND e.completed_at IS NULL
                       AND (NOT $13 OR EXISTS(SELECT FROM workflow_mcp_review_tickets q
                           WHERE (q.company_id,q.run_id,q.execution_id,q.authority_job_id,q.authority_scope_id)
                                 =(r.company_id,r.id,e.id,j.id,r.meta_financial_scope)
                             AND (q.authority_connection_id,q.authority_revision,q.authority_credential_revision)
                                 =($3,$4,$5)
                             AND q.turn_id IS NULL AND workflow_mcp_local_guard_ready(q,transaction_timestamp())))
                 )"
            ))
            .bind(self.scope.company.as_uuid())
            .bind(self.financial)
            .bind(self.pin.connection)
            .bind(self.pin.revision)
            .bind(self.pin.credential_revision)
            .bind(self.scope.run.as_uuid())
            .bind(root.as_uuid())
            .bind(self.scope.execution.as_uuid())
            .bind(self.scope.job.0)
            .bind(self.position.0)
            .bind(self.position.1)
            .bind(self.due)
            .bind(self.local)
            .fetch_one(db)
            .await
            .map_err(Into::into)
        }
    }

    struct Pending {
        requested: DateTime<Utc>,
        deadline: DateTime<Utc>,
        wait: DiscoveryWait,
    }

    struct Observer {
        expected: ActivationRequest,
        pending: Option<Pending>,
        committed: Option<DiscoveryWait>,
    }

    tokio::task_local! {
        static OBSERVER: RefCell<Observer>;
    }

    pub(in crate::adapters::persistence::workflow) async fn capture<F: Future>(
        scope: ActivationRequest,
        process: F,
    ) -> (F::Output, Option<DiscoveryWait>) {
        OBSERVER
            .scope(
                RefCell::new(Observer {
                    expected: scope,
                    pending: None,
                    committed: None,
                }),
                async move {
                    let outcome = process.await;
                    (
                        outcome,
                        OBSERVER.with(|observer| observer.borrow_mut().committed.take()),
                    )
                },
            )
            .await
    }

    pub(super) fn stage(
        persistence: &PostgresPersistence,
        current: &Current,
        scope: ActivationRequest,
        position: (i32, Option<Uuid>),
        deadline: DateTime<Utc>,
        until: DateTime<Utc>,
        local: bool,
    ) {
        let _ = OBSERVER.try_with(|observer| {
            let mut observer = observer.borrow_mut();
            let saved = until.min(deadline);
            if observer.expected == scope
                && let Ok((identity, pin, _)) = connection(persistence, scope.company, current)
                && let Some(due) = DateTime::from_timestamp_micros(saved.timestamp_micros())
            {
                observer.pending = Some(Pending {
                    requested: until,
                    deadline,
                    wait: DiscoveryWait {
                        scope,
                        position,
                        due,
                        identity,
                        local,
                        financial: current.id,
                        pin,
                    },
                });
            }
        });
    }

    pub(super) fn persist(
        scope: ActivationRequest,
        financial: Uuid,
        position: (i32, Option<Uuid>),
        until: DateTime<Utc>,
        saved: Option<DateTime<Utc>>,
    ) {
        let _ = OBSERVER.try_with(|observer| {
            let mut observer = observer.borrow_mut();
            if let (Some(mut pending), Some(saved)) = (observer.pending.take(), saved)
                && saved >= pending.wait.due
                && saved <= pending.deadline
                && observer.expected == scope
                && pending.wait.scope == scope
                && pending.wait.position == position
                && pending.wait.financial == financial
                && pending.requested == until
            {
                pending.wait.due = saved;
                observer.committed = Some(pending.wait);
            }
        });
    }

    #[tokio::test]
    async fn discovery_observation_requires_the_exact_successfully_saved_delay() {
        use crate::application::workflow::{activation::WorkflowJobId, worker::WorkDisposition};
        let scope = ActivationRequest {
            company: CompanyId::new(Uuid::new_v4()),
            run: RunId::new(Uuid::new_v4()),
            execution: ExecutionId::new(Uuid::new_v4()),
            job: WorkflowJobId(Uuid::new_v4()),
        };
        let wrong_scope = ActivationRequest {
            job: WorkflowJobId(Uuid::new_v4()),
            ..scope
        };
        let financial = Uuid::new_v4();
        let position = (2, Some(Uuid::new_v4()));
        let requested = Utc::now() + TimeDelta::seconds(40);
        let due = requested + TimeDelta::milliseconds(2);
        let deadline = requested + TimeDelta::seconds(1);
        let pin = ReviewDiscoveryPin {
            company: scope.company.as_uuid(),
            connection: Uuid::new_v4(),
            revision: 1,
            credential_revision: 1,
        };
        let ((), absent) = capture(scope, async {
            persist(scope, financial, position, requested, Some(due))
        })
        .await;
        assert!(absent.is_none());
        for (tested_scope, tested_financial, tested_position, tested_until, saved, expected) in [
            (scope, financial, position, requested, Some(due), true),
            (scope, financial, position, requested, None, false),
            (
                wrong_scope,
                financial,
                position,
                requested,
                Some(due),
                false,
            ),
            (scope, Uuid::new_v4(), position, requested, Some(due), false),
            (
                scope,
                financial,
                (3, position.1),
                requested,
                Some(due),
                false,
            ),
            (scope, financial, (2, None), requested, Some(due), false),
            (
                scope,
                financial,
                position,
                requested + TimeDelta::seconds(1),
                Some(due),
                false,
            ),
            (
                scope,
                financial,
                position,
                requested,
                Some(requested - TimeDelta::milliseconds(1)),
                false,
            ),
            (
                scope,
                financial,
                position,
                requested,
                Some(deadline + TimeDelta::milliseconds(1)),
                false,
            ),
        ] {
            let (outcome, observed) = capture(scope, async {
                let endpoint =
                    McpEndpoint::try_from("http://127.0.0.1:8809/mcp".to_owned()).unwrap();
                let secret = secrecy::SecretString::new("fixture-bearer".into());
                let identity = ReviewSessionIdentity::for_bearer(endpoint, &secret);
                OBSERVER.with(|observer| {
                    observer.borrow_mut().pending = Some(Pending {
                        requested,
                        deadline,
                        wait: DiscoveryWait {
                            scope,
                            position,
                            due: requested,
                            identity,
                            local: false,
                            financial,
                            pin,
                        },
                    });
                });
                persist(
                    tested_scope,
                    tested_financial,
                    tested_position,
                    tested_until,
                    saved,
                );
                WorkDisposition::Done
            })
            .await;
            assert_eq!(outcome, WorkDisposition::Done);
            assert_eq!(observed.is_some(), expected);
            if let Some(wait) = observed {
                assert!(wait.matches(scope.company, scope.job.0, position, due));
                assert!(!wait.matches(scope.company, wrong_scope.job.0, position, due));
                assert!(!wait.matches(CompanyId::new(Uuid::new_v4()), scope.job.0, position, due));
                assert!(!wait.matches(scope.company, scope.job.0, (3, position.1), due));
                assert!(!wait.matches(scope.company, scope.job.0, (2, None), due));
                assert!(!wait.matches(scope.company, scope.job.0, position, requested));
            }
        }
    }
}
