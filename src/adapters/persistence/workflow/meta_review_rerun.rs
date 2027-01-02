use super::{
    meta_review_authority::{self, DecisionProofs},
    *,
};
use crate::application::workflow::{
    PreparedAdmission,
    actions::ActionRequest,
    activation::ActivationRequest,
    meta_review::{self, ReviewRerun, ReviewRerunStorage, SavedReview},
};
use serde_json::{Value, json};

#[derive(sqlx::FromRow)]
struct Original {
    binding_id: Uuid,
    binding_revision: i64,
    version_id: Uuid,
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    thread_id: Option<Uuid>,
    input: Value,
    params: Value,
    resources: Value,
    arguments: Value,
    digest: String,
    decision_digest: Vec<u8>,
}

impl Original {
    fn association(&self) -> AppResult<RelatedAssociation> {
        association::association_from_columns(association::AssociationColumns {
            channel_id: self.channel_id,
            principal_id: self.principal_id,
            thread_id: self.thread_id,
        })
    }

    fn input(&self) -> Value {
        json!({"scheduled_for":self.input["scheduled_for"],"review_replay":self.arguments})
    }
}

pub(super) async fn record_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    output: &Value,
    proof: &DecisionProofs,
) -> AppResult<()> {
    if !serde_json::to_vec(output).is_ok_and(|bytes| bytes.len() <= meta_review::MAX_ASSEMBLY_BYTES)
        || !output["items"]
            .as_array()
            .is_some_and(|items| (1..=3).contains(&items.len()))
    {
        return Err(AppError::BadRequest(
            "Scheduled Meta review assembly exceeds its bounds".into(),
        ));
    }
    meta_review::verify_keys(output)?;
    proof.check_actions(output)?;
    let rows = sqlx::query(
        "INSERT INTO workflow_meta_review_assemblies(company_id,run_id,execution_id,digest,decision_digest)
         SELECT e.company_id,e.run_id,e.id,sha256(convert_to(e.committed_output::text,'UTF8')),$6
           FROM workflow_executions e JOIN workflow_runs r ON (r.company_id,r.id)=(e.company_id,e.run_id)
          WHERE (e.company_id,e.run_id,e.id)=($1,$2,$3) AND e.step_id=$4 AND e.committed_output=$5
            AND r.parent_run_id IS NULL AND r.input->'scheduled_for'=$5->'review_precondition'->'scheduled_for'
            AND r.params->'store'=$5->'review_precondition'->'authority'->'store'",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .bind(meta_review::ASSEMBLY_STEP).bind(output).bind(&proof.digest)
        .execute(db).await?.rows_affected();
    if rows != 1 {
        return Err(invalid());
    }
    Ok(())
}

pub(super) async fn assembly_decisions_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<DecisionProofs> {
    meta_review_authority::require_run_on(db, company, run).await?;
    let original: Option<Uuid> = sqlx::query_scalar(
        "SELECT rerun_of_run_id FROM workflow_runs WHERE (company_id,id)=($1,$2)",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(&mut *db)
    .await?;
    let Some(original) = original.map(RunId::new) else {
        return meta_review_authority::decision_proofs_on(db, company, run).await;
    };
    meta_review_authority::require_run_on(db, company, original).await?;
    let proof = meta_review_authority::decision_proofs_on(db, company, original).await?;
    protected_assembly_on(db, company, original, None, &proof).await?;
    Ok(proof)
}

async fn protected_assembly_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    arguments: Option<&Value>,
    proof: &DecisionProofs,
) -> AppResult<()> {
    let rows: Vec<(Vec<u8>, Value)> = sqlx::query_as(
        "SELECT a.decision_digest,e.committed_output FROM workflow_meta_review_assemblies a
         JOIN workflow_executions e ON (e.company_id,e.run_id,e.id)=(a.company_id,a.run_id,a.execution_id)
         WHERE (a.company_id,a.run_id)=($1,$2) AND e.step_id=$3 AND e.completed_at IS NOT NULL
           AND a.digest=sha256(convert_to(e.committed_output::text,'UTF8'))
           AND ($4::jsonb IS NULL OR e.committed_output=$4) LIMIT 2 FOR SHARE OF a",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(meta_review::ASSEMBLY_STEP)
    .bind(arguments)
    .fetch_all(db)
    .await?;
    let [(digest, committed)] = rows.as_slice() else {
        return Err(missing());
    };
    if digest != &proof.digest {
        return Err(invalid());
    }
    proof.check_actions(committed)
}

pub(super) async fn filing_on(db: &mut PgConnection, request: &ActionRequest) -> AppResult<()> {
    if request.context.meta_review.is_some() {
        match request.operation_key.as_str() {
            "propose_batch" => {
                let scope = request.scope;
                let proof = assembly_decisions_on(db, scope.company, scope.run).await?;
                protected_assembly_on(
                    db,
                    scope.company,
                    scope.run,
                    Some(&request.arguments),
                    &proof,
                )
                .await?;
            }
            "update_idea" => Box::pin(verdict_on(db, request)).await?,
            _ => {}
        }
    }
    Ok(())
}

async fn verdict_on(db: &mut PgConnection, request: &ActionRequest) -> AppResult<()> {
    let scope = request.scope;
    meta_review_authority::require_run_on(db, scope.company, scope.run).await?;
    let rows: Vec<(Value, Value)> = sqlx::query_as(
        "SELECT plan.committed_output,decision.committed_output
           FROM workflow_executions AS write
           JOIN workflow_executions AS plan ON (plan.company_id,plan.run_id)=(write.company_id,write.run_id)
           JOIN workflow_executions AS decision ON (decision.company_id,decision.run_id)=(write.company_id,write.run_id)
           JOIN workflow_meta_review_decisions AS proof
             ON (proof.company_id,proof.run_id,proof.execution_id)=(decision.company_id,decision.run_id,decision.id)
           JOIN workflow_runs AS run ON (run.company_id,run.id)=(write.company_id,write.run_id)
          WHERE (write.company_id,write.run_id,write.id)=($1,$2,$3)
            AND run.input->'scheduled_for'=$4->'query'->'review_precondition'->'scheduled_for'
            AND run.params->'store'=$4->'query'->'review_precondition'->'authority'->'store'
            AND plan.completed_at IS NOT NULL AND decision.completed_at IS NOT NULL
            AND plan.committed_output=$4 AND decision.committed_output IS NOT NULL
            AND (write.step_id,plan.step_id,decision.step_id) IN
                (('write_verdict_set','freeze_verdict_set','verdict_set'),
                 ('write_verdict_ad','freeze_verdict_ad','verdict_ad'))
          LIMIT 2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(&request.arguments)
    .fetch_all(&mut *db)
    .await?;
    let [(plan, decision)] = rows.as_slice() else {
        return Err(invalid());
    };
    if plan["verdict"] != decision["choice"]
        || plan["status_reason"] != decision["data"]["reason"]
        || !matches!(plan["verdict"].as_str(), Some("winner" | "loser"))
        || plan["client_key"].as_str() != request.idempotency.as_ref().map(|key| key.as_str())
    {
        return Err(invalid());
    }
    Ok(())
}

async fn original_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    run: RunId,
    execution: ExecutionId,
    expected: Option<RelatedAssociation>,
) -> AppResult<Original> {
    let columns = expected.map(association::association_columns);
    let lock = if expected.is_some() {
        " FOR SHARE OF r,e,a"
    } else {
        ""
    };
    let query = format!(
        "SELECT r.binding_id,r.binding_revision,r.version_id,r.channel_id,r.principal_id,r.thread_id,r.input,r.params,r.resources,
                e.committed_output AS arguments,encode(a.digest,'hex') AS digest,a.decision_digest
         FROM workflow_runs r
         JOIN schedule_runs s ON (s.company_id,s.id,s.run_id)=(r.company_id,r.trigger_id,r.id) AND s.materialization_status='materialized'
         JOIN workflow_executions e ON (e.company_id,e.run_id,e.id)=(r.company_id,r.id,$3)
         JOIN workflow_meta_review_assemblies a ON (a.company_id,a.run_id,a.execution_id)=(e.company_id,e.run_id,e.id)
         WHERE (r.company_id,r.id,r.actor_id)=($1,$2,$4) AND r.parent_run_id IS NULL AND r.rerun_of_run_id IS NULL
           AND r.deadline>clock_timestamp() AND r.state IN ('running','waiting','succeeded','failed')
           AND e.step_id=$5 AND e.completed_at IS NOT NULL AND e.committed_output IS NOT NULL
           AND octet_length(e.committed_output::text)<=$6 AND a.digest=sha256(convert_to(e.committed_output::text,'UTF8'))
           AND r.input->>'scheduled_for'=to_char(s.scheduled_for AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"')
           AND r.input->'scheduled_for'=e.committed_output->'review_precondition'->'scheduled_for'
           AND (NOT $7::boolean OR (r.channel_id IS NOT DISTINCT FROM $8 AND r.principal_id IS NOT DISTINCT FROM $9 AND r.thread_id IS NOT DISTINCT FROM $10)){lock}",
    );
    let original: Original = sqlx::query_as(&query)
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .bind(execution.as_uuid())
        .bind(actor.user_id())
        .bind(meta_review::ASSEMBLY_STEP)
        .bind(meta_review::MAX_ASSEMBLY_BYTES as i32)
        .bind(expected.is_some())
        .bind(columns.as_ref().and_then(|columns| columns.channel_id))
        .bind(columns.as_ref().and_then(|columns| columns.principal_id))
        .bind(columns.as_ref().and_then(|columns| columns.thread_id))
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(missing)?;
    if expected.is_none() {
        association::authorize_association(tx, company, actor, original.association()?).await?;
    }
    meta_review::verify_keys(&original.arguments)?;
    if original.params["store"] != original.arguments["review_precondition"]["authority"]["store"] {
        return Err(invalid());
    }
    let mismatched: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT FROM workflow_executions e
           JOIN workflow_action_intents i ON (i.company_id,i.run_id,i.execution_id)=(e.company_id,e.run_id,e.id)
          WHERE (e.company_id,e.run_id,e.step_id)=($1,$2,'propose')
            AND (i.operation->'arguments' IS DISTINCT FROM $3 OR i.operation->'idempotency' IS DISTINCT FROM $3->'client_key'))",
    ).bind(company.as_uuid()).bind(run.as_uuid()).bind(&original.arguments)
      .fetch_one(&mut **tx).await?;
    if mismatched
        || !serde_json::to_vec(&original.arguments).is_ok_and(|bytes| bytes.len() <= 48 * 1024)
    {
        return Err(AppError::Conflict(
            "Stored Meta review arguments differ from the committed assembly".into(),
        ));
    }
    Ok(original)
}

pub(super) async fn verify_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    assembly: ExecutionId,
) -> AppResult<()> {
    let run = command.rerun_of().ok_or_else(missing)?;
    meta_review_authority::require_run_on(tx, command.company_id(), run).await?;
    let original = original_on(
        tx,
        command.company_id(),
        command.actor(),
        run,
        assembly,
        Some(command.association()),
    )
    .await?;
    let proof = meta_review_authority::decision_proofs_on(tx, command.company_id(), run).await?;
    if proof.digest != original.decision_digest {
        return Err(invalid());
    }
    proof.check_actions(&original.arguments)?;
    let current = command.binding();
    let revision = i64::try_from(current.revision().get()).map_err(|_| invalid())?;
    let resources = serde_json::to_value(current.resources()).map_err(|_| invalid())?;
    if original.binding_id != current.id().as_uuid()
        || original.version_id != command.version_id().as_uuid()
        || original.binding_revision != revision
        || original.association()? != command.association()
        || original.params != *current.params()
        || original.resources != resources
        || &original.input() != command.input()
    {
        return Err(AppError::Conflict(
            "The saved Meta review scope changed".into(),
        ));
    }
    super::mcp::verify_review_pins_on(
        tx,
        current.company_id(),
        &meta_review::connection_pins(current.resources(), current.params())?,
    )
    .await
}

#[async_trait]
impl ReviewRerunStorage for PostgresPersistence {
    async fn review_rerun(&self, command: &ReviewRerun) -> AppResult<SavedReview> {
        super::meta_financial::guard_review_assembly(
            self,
            command.company,
            command.original,
            command.actor.user_id(),
        )
        .await?;
        let mut tx = self.pool().begin().await?;
        // A preliminary read constructs the proposed input. Admission checks the
        // same stored assembly again under its native authority and binding locks.
        let original = original_on(
            &mut tx,
            command.company,
            command.actor,
            command.original,
            command.assembly,
            None,
        )
        .await?;
        let revision = u64::try_from(original.binding_revision)
            .ok()
            .and_then(BindingRevision::new)
            .ok_or_else(invalid)?;
        let saved = SavedReview {
            binding: WorkflowBindingId::new(original.binding_id),
            revision,
            association: original.association()?,
            input: original.input(),
            digest: original.digest,
        };
        tx.commit().await?;
        Ok(saved)
    }
}
