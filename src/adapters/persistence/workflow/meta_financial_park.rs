//! Leave a protected authority delay with its exact workflow and result owners.
use super::*;
use crate::application::workflow::{
    activation::ActivationRequest,
    lease::{ProtectedAuthorityBoundary, ProtectedAuthorityDelay, WorkflowFence},
};
use chrono::{DateTime, Utc};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    ActionUnentered,
    ActionResult,
    ModelUnentered,
    ModelResult,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::ActionUnentered => "action_unentered",
            Self::ActionResult => "action_result",
            Self::ModelUnentered => "model_unentered",
            Self::ModelResult => "model_result",
        }
    }

    fn result(value: &str) -> Option<Self> {
        match value {
            "action_result" => Some(Self::ActionResult),
            "model_result" => Some(Self::ModelResult),
            _ => None,
        }
    }
}

#[derive(Clone, sqlx::FromRow, PartialEq, Eq)]
struct Evidence {
    source: Uuid,
    proof: Vec<u8>,
}

async fn witness_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    kind: Kind,
) -> AppResult<Option<Evidence>> {
    let mut witnesses: Vec<Evidence> = sqlx::query_as(
        "SELECT source,proof FROM public.workflow_protected_turn_witness($1,$2,$3,$4,$5)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(scope.job.0)
    .bind(kind.as_str())
    .fetch_all(db)
    .await?;
    Ok(if witnesses.len() == 1 {
        witnesses.pop()
    } else {
        None
    })
}

async fn find(
    db: &mut PgConnection,
    fence: WorkflowFence,
    boundary: ProtectedAuthorityBoundary,
) -> AppResult<Option<(Kind, Evidence)>> {
    use ProtectedAuthorityBoundary::*;
    let kinds = match boundary {
        ActionEntry => &[Kind::ActionResult, Kind::ActionUnentered][..],
        ActionResult => &[Kind::ActionResult],
        ModelPreparation | ModelReady | ModelEntry => &[Kind::ModelUnentered],
        ModelResult => &[Kind::ModelResult],
        Completion => &[Kind::ActionResult, Kind::ModelResult],
        Renewal => &[
            Kind::ActionResult,
            Kind::ModelResult,
            Kind::ActionUnentered,
            Kind::ModelUnentered,
        ],
    };
    for &kind in kinds {
        if let Some(witness) = witness_on(db, fence.scope, kind).await? {
            return Ok(Some((kind, witness)));
        }
    }
    Ok(None)
}

pub(super) async fn park_on(
    db: &mut PgConnection,
    fence: WorkflowFence,
    delay: ProtectedAuthorityDelay,
) -> AppResult<bool> {
    let scope = fence.scope;
    let Some(cutoff) = owner_on(db, fence, delay.scope).await? else {
        return Ok(false);
    };
    if !super::meta_financial::local_live_on(db, scope.company, delay.scope).await? {
        return Ok(false);
    }
    let Some((kind, evidence)) = find(db, fence, delay.boundary).await? else {
        return Ok(false);
    };
    if kind == Kind::ModelResult
        && !sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT FROM task_harness_runs
             WHERE (company_id,workflow_run_id,workflow_execution_id,task_id,id,workflow_generation,
                    workflow_worker_id,workflow_attempt)=($1,$2,$3,$4,$5,$6,$7,$8))",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(scope.job.0)
        .bind(evidence.source)
        .bind(fence.generation.0)
        .bind(fence.worker.0)
        .bind(fence.attempt.0)
        .fetch_one(&mut *db)
        .await?
    {
        return Ok(false);
    }
    let attempt: Uuid = sqlx::query_scalar(
        "UPDATE task_attempts
         SET status='completed',finished_at=clock_timestamp(),stop_reason='protected_authority_parked',
             meta_financial_scope_id=$5,meta_financial_park_kind=$6,
             meta_financial_source_id=$7,meta_financial_proof=$8
         WHERE (task_id,attempt_number,execution_generation,worker_id)=($1,$2,$3,$4)
           AND status='processing'
         RETURNING id",
    ).bind(scope.job.0).bind(fence.attempt.0).bind(fence.generation.0).bind(fence.worker.0)
        .bind(delay.scope).bind(kind.as_str()).bind(evidence.source).bind(evidence.proof)
        .fetch_optional(&mut *db).await?.ok_or_else(invalid)?;
    let parked = sqlx::query(
        "UPDATE background_tasks j SET status='pending',worker_id=NULL,execution_generation=NULL,
           locked_at=NULL,lock_expires_at=NULL,continuation_count=continuation_count+1,
           meta_financial_park_attempt=$7,meta_financial_retry_at=least($8,greatest(
               $9,clock_timestamp()+interval '1 second')),updated_at=clock_timestamp()
         WHERE (j.company_id,j.id,j.workflow_execution_id,j.worker_id,j.execution_generation,j.attempt_ordinal)
             =($1,$2,$3,$4,$5,$6) AND j.status='processing' AND j.lock_expires_at>clock_timestamp()",
    ).bind(scope.company.as_uuid()).bind(scope.job.0).bind(scope.execution.as_uuid())
        .bind(fence.worker.0).bind(fence.generation.0).bind(fence.attempt.0)
        .bind(attempt).bind(cutoff).bind(delay.until).execute(db).await?;
    if parked.rows_affected() != 1 {
        return Err(super::persistence_bound::refused(
            "protected authority park",
        ));
    }
    Ok(true)
}

async fn owner_on(
    db: &mut PgConnection,
    fence: WorkflowFence,
    financial: Uuid,
) -> AppResult<Option<DateTime<Utc>>> {
    let scope = fence.scope;
    // The caller already holds the run, execution and live job locks.
    sqlx::query_scalar(
        "SELECT r.deadline FROM background_tasks j
         JOIN workflow_executions e ON (e.company_id,e.id)=(j.company_id,j.workflow_execution_id)
         JOIN workflow_runs r ON (r.company_id,r.id)=(e.company_id,e.run_id)
         WHERE (j.company_id,j.id,e.id,r.id,r.meta_financial_scope)=($1,$2,$3,$4,$5)
           AND (j.worker_id,j.execution_generation,j.attempt_ordinal)=($6,$7,$8)
           AND j.status='processing' AND j.lock_expires_at>clock_timestamp()
           AND j.continuation_count<public.workflow_job_continuation_limit()
           AND r.deadline>clock_timestamp() AND r.state IN ('queued','running')
           AND e.completed_at IS NULL",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.job.0)
    .bind(scope.execution.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(financial)
    .bind(fence.worker.0)
    .bind(fence.generation.0)
    .bind(fence.attempt.0)
    .fetch_optional(db)
    .await
    .map_err(Into::into)
}

#[derive(sqlx::FromRow)]
struct StoredPark {
    id: Uuid,
    meta_financial_park_kind: String,
    meta_financial_scope_id: Uuid,
    current_scope_id: Option<Uuid>,
    meta_financial_source_id: Uuid,
    meta_financial_proof: Vec<u8>,
}

async fn saved_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
) -> AppResult<Option<StoredPark>> {
    sqlx::query_as(
        "SELECT a.id,a.meta_financial_park_kind,a.meta_financial_scope_id,
                r.meta_financial_scope AS current_scope_id,a.meta_financial_source_id,a.meta_financial_proof
         FROM background_tasks j
         JOIN workflow_executions e ON (e.company_id,e.id)=(j.company_id,j.workflow_execution_id)
         JOIN workflow_runs r ON (r.company_id,r.id)=(e.company_id,e.run_id)
         JOIN task_attempts a ON (a.task_id,a.id)=(j.id,j.meta_financial_park_attempt)
         WHERE (r.company_id,r.id,e.id,j.id)=($1,$2,$3,$4)
           AND a.stop_reason='protected_authority_parked' AND j.status='pending'",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(scope.job.0)
    .fetch_optional(db)
    .await
    .map_err(Into::into)
}

pub(super) async fn matches_claim_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    source: super::lease_claim::ClaimSource,
) -> AppResult<bool> {
    let saved = saved_on(db, scope).await?;
    use super::lease_claim::ClaimSource;
    match (source, saved) {
        (ClaimSource::Handler, None) => Ok(false),
        (ClaimSource::Handler, Some(_)) => Ok(false),
        (ClaimSource::ProtectedResult(id), Some(saved)) => Ok(id == saved.id
            && saved.current_scope_id == Some(saved.meta_financial_scope_id)
            && Kind::result(&saved.meta_financial_park_kind).is_some()),
        (ClaimSource::ProtectedStart(financial), Some(saved)) => Ok(saved.current_scope_id
            == Some(financial)
            && saved.meta_financial_scope_id == financial
            && matches!(
                saved.meta_financial_park_kind.as_str(),
                "action_unentered" | "model_unentered"
            )),
        (ClaimSource::ProtectedResult(id), None) => Ok(ResultWitness::reconciled_on(db, scope)
            .await?
            .is_some_and(|receipt| receipt.id == id)),
        (ClaimSource::ProtectedStart(_), None) => Ok(false),
    }
}

/// The preparation owner precedes an attempt. Old unentered evidence never
/// changes identity when pending authority must wait again.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct StartWitness {
    pub ordinal: i32,
    pub park: Option<Uuid>,
    kind: Kind,
    evidence: Option<Evidence>,
}

impl StartWitness {
    pub(super) async fn read_on(
        db: &mut PgConnection,
        scope: ActivationRequest,
        financial: Uuid,
        kind: Kind,
    ) -> AppResult<Option<Self>> {
        let job: Option<(i32, Option<Uuid>)> = sqlx::query_as(
            "SELECT j.attempt_ordinal,j.meta_financial_park_attempt
             FROM background_tasks j
             JOIN workflow_executions e ON (e.company_id,e.id)=(j.company_id,j.workflow_execution_id)
             JOIN workflow_runs r ON (r.company_id,r.id)=(e.company_id,e.run_id)
             WHERE (r.company_id,r.id,e.id,j.id,r.meta_financial_scope)=($1,$2,$3,$4,$5)
               AND e.completed_at IS NULL AND j.status='pending' AND j.run_at<=clock_timestamp()
               AND j.retry_count<j.max_retries AND r.state IN ('queued','running')
               AND r.deadline>clock_timestamp()",
        )
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .bind(scope.job.0).bind(financial)
        .fetch_optional(&mut *db).await?;
        let Some((ordinal, park)) = job else {
            return Ok(None);
        };
        let evidence = if let Some(id) = park {
            let Some(saved) = saved_on(db, scope).await? else {
                return Ok(None);
            };
            if saved.id != id
                || saved.current_scope_id != Some(financial)
                || saved.meta_financial_scope_id != financial
                || saved.meta_financial_park_kind != kind.as_str()
            {
                return Ok(None);
            }
            let expected = Evidence {
                source: saved.meta_financial_source_id,
                proof: saved.meta_financial_proof,
            };
            if witness_on(db, scope, kind).await?.as_ref() != Some(&expected) {
                return Ok(None);
            }
            Some(expected)
        } else {
            if kind != Kind::ActionUnentered {
                return Ok(None);
            }
            let first: bool = sqlx::query_scalar(
                "SELECT NOT EXISTS(SELECT FROM workflow_action_dispatches
                    WHERE (company_id,run_id,execution_id)=($1,$2,$3))
                  AND NOT EXISTS(SELECT FROM workflow_action_remote_entries
                    WHERE (company_id,run_id,execution_id)=($1,$2,$3))",
            )
            .bind(scope.company.as_uuid())
            .bind(scope.run.as_uuid())
            .bind(scope.execution.as_uuid())
            .fetch_one(db)
            .await?;
            if !first {
                return Ok(None);
            }
            None
        };
        Ok(Some(Self {
            ordinal,
            park,
            kind,
            evidence,
        }))
    }

    pub(super) async fn matches_on(
        &self,
        db: &mut PgConnection,
        scope: ActivationRequest,
        financial: Uuid,
    ) -> AppResult<bool> {
        Ok(Self::read_on(db, scope, financial, self.kind)
            .await?
            .as_ref()
            == Some(self))
    }
}

#[cfg_attr(test, derive(Clone, PartialEq, Eq))]
pub(super) struct ResultWitness {
    pub id: Uuid,
    pub financial_scope: Uuid,
    pub position: (i32, Option<Uuid>),
    kind: Kind,
    evidence: Evidence,
}

impl ResultWitness {
    #[cfg(test)]
    pub(super) fn fixture_action_result(
        financial_scope: Uuid,
        position: (i32, Option<Uuid>),
        source: Uuid,
        proof: Vec<u8>,
    ) -> Self {
        Self {
            id: position.1.unwrap(),
            financial_scope,
            position,
            kind: Kind::ActionResult,
            evidence: Evidence { source, proof },
        }
    }

    pub(super) async fn pending(
        db: &mut PgConnection,
        scope: ActivationRequest,
    ) -> AppResult<Option<Self>> {
        let pending: Option<(Option<Uuid>,i32,Option<Uuid>)> = sqlx::query_as(
            "SELECT r.meta_financial_scope,j.attempt_ordinal,j.meta_financial_park_attempt
             FROM background_tasks j JOIN workflow_executions e ON (e.company_id,e.id)=(j.company_id,j.workflow_execution_id)
             JOIN workflow_runs r ON (r.company_id,r.id)=(e.company_id,e.run_id)
             WHERE (r.company_id,r.id,e.id,j.id)=($1,$2,$3,$4) AND j.status='pending'",
        ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
         .bind(scope.job.0).fetch_optional(&mut *db).await?;
        let (ordinal, park) = match pending {
            Some((Some(_), _, None)) => return Self::reconciled_on(db, scope).await,
            Some((_, ordinal, Some(park))) => (ordinal, park),
            _ => return Ok(None),
        };
        let Some(saved) = saved_on(db, scope).await?.filter(|saved| saved.id == park) else {
            return Ok(None);
        };
        Ok(
            Kind::result(&saved.meta_financial_park_kind).map(|kind| Self {
                id: saved.id,
                financial_scope: saved.meta_financial_scope_id,
                position: (ordinal, Some(park)),
                kind,
                evidence: Evidence {
                    source: saved.meta_financial_source_id,
                    proof: saved.meta_financial_proof,
                },
            }),
        )
    }

    async fn reconciled_on(
        db: &mut PgConnection,
        scope: ActivationRequest,
    ) -> AppResult<Option<Self>> {
        // Only the existing exact, active R14 reopening episode may deliver
        // a native applied receipt without a previous authority park.
        let row: Option<(Uuid, Uuid, i32)> = sqlx::query_as(
            "WITH pending AS MATERIALIZED (
                 SELECT r.meta_financial_scope,j.attempt_ordinal FROM workflow_runs r
                 JOIN background_tasks j ON (j.company_id,j.id,j.workflow_execution_id)=($1,$4,$3)
                 WHERE (r.company_id,r.id)=($1,$2) AND r.meta_financial_scope IS NOT NULL
                   AND workflow_action_pending_claim_episode($1,$2,$3,$4) IS NOT NULL
             ) SELECT pending.meta_financial_scope,original.entry_id,pending.attempt_ordinal FROM pending
               CROSS JOIN workflow_native_reconciled_receipt($1,$2,$3,$4) original",
        )
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .bind(scope.job.0).fetch_optional(&mut *db).await?;
        let Some((financial_scope, entry, ordinal)) = row else {
            return Ok(None);
        };
        let kind = Kind::ActionResult;
        let evidence = witness_on(db, scope, kind)
            .await?
            .filter(|witness| witness.source == entry);
        Ok(evidence.map(|evidence| Self {
            id: entry,
            financial_scope,
            position: (ordinal, None),
            kind,
            evidence,
        }))
    }

    pub(super) fn capacity(&self) -> i16 {
        match self.kind {
            Kind::ActionResult => 3,
            Kind::ModelResult => 4,
            Kind::ActionUnentered | Kind::ModelUnentered => {
                unreachable!("only result witnesses become a result turn")
            }
        }
    }

    pub(super) async fn verify_on(
        &self,
        db: &mut PgConnection,
        scope: ActivationRequest,
    ) -> AppResult<bool> {
        let actual = witness_on(db, scope, self.kind).await?;
        Ok(actual.as_ref() == Some(&self.evidence))
    }

    pub(super) async fn prepare_model(
        &self,
        db: &mut PgConnection,
        scope: ActivationRequest,
    ) -> AppResult<()> {
        if self.kind != Kind::ModelResult {
            return Ok(());
        }
        let prepared: Value = sqlx::query_scalar(
            "SELECT workflow_prepared FROM task_harness_runs
             WHERE (company_id,workflow_run_id,workflow_execution_id,task_id,id)=($1,$2,$3,$4,$5)",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(scope.job.0)
        .bind(self.evidence.source)
        .fetch_optional(db)
        .await?
        .ok_or_else(missing)?;
        crate::application::workflow::agent::check_financial_preparation(&prepared)
    }

    pub(super) async fn output(
        &self,
        db: &mut PgConnection,
        scope: ActivationRequest,
    ) -> AppResult<crate::application::workflow::lease::WorkflowHandlerResult> {
        if !self.verify_on(&mut *db, scope).await? {
            return Err(crate::application::workflow::meta_financial::denied());
        }
        let output: Value = match self.kind {
            Kind::ActionResult => {
                let result = sqlx::query_scalar(
                    "SELECT c.result FROM workflow_action_receipts c
                     LEFT JOIN workflow_native_reconciled_receipt($1,$2,$3,$5) original ON original.invocation_id=c.invocation_id
                     WHERE (c.company_id,c.run_id,c.execution_id,coalesce(c.remote_entry_id,original.entry_id))=($1,$2,$3,$4)",
                )
                .bind(scope.company.as_uuid())
                .bind(scope.run.as_uuid())
                .bind(scope.execution.as_uuid())
                .bind(self.evidence.source)
                .bind(scope.job.0)
                .fetch_optional(db)
                .await?
                .ok_or_else(missing)?;
                return Ok(crate::application::workflow::mcp::committed_result(result));
            }
            Kind::ModelResult => {
                let (checkpoint,prepared): (Value,Value) = sqlx::query_as(
                    "SELECT checkpoint,workflow_prepared FROM task_harness_runs
                     WHERE (company_id,workflow_run_id,workflow_execution_id,task_id,id)=($1,$2,$3,$4,$5)",
                ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
                    .bind(scope.job.0).bind(self.evidence.source).fetch_optional(db).await?.ok_or_else(missing)?;
                let saved =
                    super::super::harness_checkpoint::decode(self.evidence.source, checkpoint)?;
                use crate::application::workflow::agent::{
                    check_financial_preparation, preparation_fingerprint,
                };
                check_financial_preparation(&prepared)?;
                if saved.identity.company_id != scope.company.as_uuid()
                    || saved.identity.task_id != scope.job.0
                    || !super::meta_financial::model_allowed(
                        saved.identity.agent_id,
                        saved.identity.provider.as_str(),
                    )
                    || saved.identity.capability_fingerprint != preparation_fingerprint(&prepared)
                    || !saved.invocations.is_empty()
                {
                    return Err(crate::application::workflow::meta_financial::denied());
                }
                let final_output = saved.final_output.ok_or_else(invalid)?;
                let structured = final_output.structured.ok_or_else(invalid)?;
                serde_json::from_str(structured.body()).map_err(|_| invalid())?
            }
            Kind::ActionUnentered | Kind::ModelUnentered => return Err(invalid()),
        };
        Ok(Ok(output))
    }
}
