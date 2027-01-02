//! Native activation and decision authority for the scheduled Meta writing workflow.
use super::*;
use crate::{
    application::{
        agent::{AgentPublicationScope, DependencyManifest},
        workflow::{
            activation::ActivationRequest,
            agent::{
                check_meta_review_preparation, meta_review_static_instructions,
                preparation_fingerprint,
            },
            agent_contract::AgentSelectionIdentity,
            binding::ConfiguredBinding,
            meta_review::{self, REVIEW_DECISIONS, VERDICT_DECISIONS},
            publication::ResolvedAgent,
        },
    },
    entities::agent_capability::AgentId,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::super::agent_publication::storage;

const PROTECTED_DECISIONS: [&str; 4] = [
    REVIEW_DECISIONS[0],
    REVIEW_DECISIONS[1],
    VERDICT_DECISIONS[0],
    VERDICT_DECISIONS[1],
];

fn unavailable() -> AppError {
    AppError::BadRequest(
        "The scheduled Meta review analyst activation is unavailable or changed".into(),
    )
}

#[derive(sqlx::FromRow)]
pub(super) struct Pin {
    pub state_revision: i64,
    configuration_revision: i64,
    version_id: Uuid,
    analyst_id: Uuid,
    analyst_revision_id: Uuid,
    instructions_digest: Vec<u8>,
}

impl Pin {
    pub(super) fn check_manifest(&self, manifest: &DependencyManifest) -> AppResult<()> {
        let [agent] = manifest.agents.as_slice() else {
            return Err(unavailable());
        };
        let [workflow] = manifest.workflows.as_slice() else {
            return Err(unavailable());
        };
        if agent.agent_id.as_uuid() != self.analyst_id
            || agent.revision_id.as_uuid() != self.analyst_revision_id
            || workflow.version_id.as_uuid() != self.version_id
            || !manifest.roles.is_empty()
        {
            return Err(unavailable());
        }
        Ok(())
    }

    pub(super) fn check_selection(&self, selection: &ResolvedAgent) -> AppResult<()> {
        if selection.agent().agent_id.as_uuid() != self.analyst_id
            || selection.revision().id.as_uuid() != self.analyst_revision_id
            || instructions_digest(&selection.agent().instructions) != self.instructions_digest
        {
            return Err(unavailable());
        }
        Ok(())
    }

    pub(super) fn check_prepared(&self, prepared: &Value, fingerprint: &str) -> AppResult<()> {
        check_meta_review_preparation(prepared)?;
        let selection: AgentSelectionIdentity =
            serde_json::from_value(prepared["selection"].clone()).map_err(|_| unavailable())?;
        let instructions = meta_review_static_instructions(prepared).ok_or_else(unavailable)?;
        if selection.agent.as_uuid() != self.analyst_id
            || selection.revision.as_uuid() != self.analyst_revision_id
            || instructions_digest(instructions) != self.instructions_digest
            || preparation_fingerprint(prepared) != fingerprint
        {
            return Err(unavailable());
        }
        Ok(())
    }
}

fn instructions_digest(instructions: &str) -> Vec<u8> {
    Sha256::digest(instructions.as_bytes()).to_vec()
}

/// Lifecycle already holds the company. Own the binding head before capturing the active analyst.
pub(super) async fn capture_on(
    tx: &mut Transaction<'_, Postgres>,
    state: &BindingState,
) -> AppResult<Pin> {
    let binding = &state.configuration;
    let company = binding.company_id();
    let analyst = meta_review::analyst(binding.bundle()).ok_or_else(unavailable)?;
    let _: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_bindings WHERE (company_id,id)=($1,$2) FOR SHARE",
    )
    .bind(company.as_uuid())
    .bind(binding.id().as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(unavailable)?;
    let scope = AgentPublicationScope {
        company,
        actor: binding.run_as(),
        agent: analyst,
    };
    let revision = storage::active_on(tx, scope)
        .await?
        .ok_or_else(unavailable)?;
    let selected = storage::revision_on(tx, scope, revision)
        .await?
        .ok_or_else(unavailable)?;
    selected.definition.hosted_model()?;
    if !selected.definition.tools.is_empty() || !selected.definition.skills.is_empty() {
        return Err(unavailable());
    }
    let manifest = super::agent_manifest::capture_on(
        tx,
        super::agent_manifest::CaptureScope {
            company,
            actor: scope.actor,
            binding,
            association: state.association,
            scope_root: RunId::new(Uuid::new_v4()),
            room: None,
        },
    )
    .await?;
    let pin = Pin {
        state_revision: revision_number(state.revision.get())?,
        configuration_revision: revision_number(binding.revision().get())?,
        version_id: binding
            .bundle()
            .compiled()
            .graph()
            .definition()
            .version_id
            .as_uuid(),
        analyst_id: analyst.as_uuid(),
        analyst_revision_id: revision.as_uuid(),
        instructions_digest: instructions_digest(&selected.definition.instructions),
    };
    pin.check_manifest(&manifest)?;
    Ok(pin)
}

pub(super) async fn insert_on(
    db: &mut PgConnection,
    binding: &ConfiguredBinding,
    pin: Pin,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO workflow_meta_review_activations
         (company_id,binding_id,state_revision,configuration_revision,version_id,analyst_id,analyst_revision_id,instructions_digest)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(binding.company_id().as_uuid())
    .bind(binding.id().as_uuid())
    .bind(pin.state_revision)
    .bind(pin.configuration_revision)
    .bind(pin.version_id)
    .bind(pin.analyst_id)
    .bind(pin.analyst_revision_id)
    .bind(pin.instructions_digest)
    .execute(db)
    .await?;
    Ok(())
}

fn revision_number(value: u64) -> AppResult<i64> {
    i64::try_from(value).map_err(|_| unavailable())
}

pub(super) async fn admission_on(
    db: &mut PgConnection,
    command: &PreparedAdmission,
) -> AppResult<Pin> {
    let binding = command.binding();
    let pin = current_on(db, command.company_id(), binding.id().as_uuid()).await?;
    if pin.configuration_revision != revision_number(binding.revision().get())?
        || pin.version_id != command.version_id().as_uuid()
        || meta_review::analyst(binding.bundle()) != Some(AgentId::new(pin.analyst_id))
    {
        return Err(unavailable());
    }
    Ok(pin)
}

/// Re-read authority after each lock wait. Passing a frozen run never selects the new head.
async fn current_on(db: &mut PgConnection, company: CompanyId, binding: Uuid) -> AppResult<Pin> {
    let (state, configuration): (i64, i64) = sqlx::query_as(
        "SELECT state_revision,configuration_revision FROM workflow_bindings
         WHERE (company_id,id)=($1,$2) AND active FOR SHARE",
    )
    .bind(company.as_uuid())
    .bind(binding)
    .fetch_optional(&mut *db)
    .await?
    .ok_or_else(unavailable)?;
    let pin: Pin = sqlx::query_as(
        "SELECT state_revision,configuration_revision,version_id,analyst_id,analyst_revision_id,instructions_digest
         FROM workflow_meta_review_activations WHERE (company_id,binding_id,state_revision)=($1,$2,$3)",
    )
    .bind(company.as_uuid())
    .bind(binding)
    .bind(state)
    .fetch_optional(&mut *db)
    .await?
    .ok_or_else(unavailable)?;
    let current: Option<Uuid> = sqlx::query_scalar(
        "SELECT revision_id FROM agent_active_revisions WHERE (company_id,agent_id)=($1,$2) FOR SHARE",
    )
    .bind(company.as_uuid())
    .bind(pin.analyst_id)
    .fetch_optional(db)
    .await?;
    if pin.configuration_revision != configuration || current != Some(pin.analyst_revision_id) {
        return Err(unavailable());
    }
    Ok(pin)
}

pub(super) async fn run_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<Option<Pin>> {
    let frozen: Option<(Uuid, i64, Uuid, i64)> = sqlx::query_as(
        "SELECT binding_id,binding_revision,version_id,meta_review_activation_state_revision
         FROM workflow_runs WHERE (company_id,id)=($1,$2) AND meta_review_activation_state_revision IS NOT NULL",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_optional(&mut *db)
    .await?;
    let Some((binding, configuration, version, state)) = frozen else {
        return Ok(None);
    };
    let pin = current_on(db, company, binding).await?;
    if pin.state_revision != state
        || pin.configuration_revision != configuration
        || pin.version_id != version
    {
        return Err(unavailable());
    }
    Ok(Some(pin))
}

pub(super) async fn require_run_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<Pin> {
    run_on(db, company, run).await?.ok_or_else(unavailable)
}

pub(super) async fn decision_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
) -> AppResult<Option<Pin>> {
    step_on(
        db,
        scope.company,
        scope.run,
        scope.execution,
        &PROTECTED_DECISIONS,
    )
    .await
}

pub(super) async fn step_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    execution: ExecutionId,
    steps: &[&str],
) -> AppResult<Option<Pin>> {
    let reviewed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_executions e JOIN workflow_runs r
            ON (r.company_id,r.id)=(e.company_id,e.run_id)
          WHERE (e.company_id,e.run_id,e.id)=($1,$2,$3) AND e.step_id=ANY($4)
            AND r.meta_review_activation_state_revision IS NOT NULL)",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(execution.as_uuid())
    .bind(steps)
    .fetch_one(&mut *db)
    .await?;
    if reviewed {
        return require_run_on(db, company, run).await.map(Some);
    }
    Ok(None)
}

pub(super) async fn record_decision_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    pin: &Pin,
    output: &Value,
) -> AppResult<()> {
    let (checkpoint, prepared, digest, body, fingerprint): (Uuid, Value, Vec<u8>, String, String) =
        sqlx::query_as(
            "SELECT h.id,h.workflow_prepared,sha256(convert_to(h.workflow_prepared::text,'UTF8')),
                h.checkpoint#>>'{final_output,structured,body}',
                h.checkpoint#>>'{identity,capability_fingerprint}'
         FROM task_harness_runs h JOIN workflow_executions e
           ON (e.company_id,e.run_id,e.id)=(h.company_id,h.workflow_run_id,h.workflow_execution_id)
         WHERE (e.company_id,e.run_id,e.id)=($1,$2,$3) AND e.completed_at IS NOT NULL
           AND h.state='completed' AND h.model_request_id IS NULL AND h.agent_id=$4
           AND h.checkpoint#>>'{final_output,structured,body}' IS NOT NULL
           AND e.step_id=ANY($5) FOR SHARE OF h",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(pin.analyst_id)
        .bind(PROTECTED_DECISIONS.as_slice())
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(unavailable)?;
    pin.check_prepared(&prepared, &fingerprint)?;
    if serde_json::from_str::<Value>(&body).ok().as_ref() != Some(output) {
        return Err(unavailable());
    }
    sqlx::query(
        "INSERT INTO workflow_meta_review_decisions(company_id,run_id,execution_id,checkpoint_id,preparation_digest)
         VALUES($1,$2,$3,$4,$5)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(checkpoint)
    .bind(digest)
    .execute(db)
    .await?;
    Ok(())
}

/// Authority for the two named review positions in their fixed set, ad order.
pub(super) struct DecisionProofs {
    pub(super) digest: Vec<u8>,
    targets: [Option<Uuid>; 2],
}

impl DecisionProofs {
    pub(super) fn check_actions(&self, arguments: &Value) -> AppResult<()> {
        let items = arguments["items"]
            .as_array()
            .filter(|items| (1..=self.targets.len()).contains(&items.len()))
            .ok_or_else(unavailable)?;
        let mut previous = None;
        for item in items {
            let intent = &item["intent"];
            let (position, target) = match intent["kind"].as_str() {
                Some("set_ad_set_budget") => (0, &intent["ad_set_id"]),
                Some("duplicate_ad_set") => (0, &intent["source_ad_set_id"]),
                Some("set_status") if intent["target"]["object"] == "ad" => {
                    (1, &intent["target"]["id"])
                }
                _ => return Err(unavailable()),
            };
            let target = target
                .as_str()
                .and_then(|id| Uuid::parse_str(id).ok())
                .filter(|id| !id.is_nil())
                .ok_or_else(unavailable)?;
            if previous.is_some_and(|earlier| position <= earlier)
                || self.targets[position] != Some(target)
            {
                return Err(unavailable());
            }
            previous = Some(position);
        }
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct DecisionProof {
    position: i32,
    step_id: String,
    execution_id: Uuid,
    checkpoint_id: Option<Uuid>,
    digest: Vec<u8>,
    target_id: Option<String>,
    model_body: Option<String>,
    committed_output: Option<Value>,
    output_digest: Option<Vec<u8>>,
}

/// The saved context must have reviewed the selected kind and ID at this exact occurrence.
/// Each ordered position then owns its completed model checkpoint or immutable evidence skip.
pub(super) async fn decision_proofs_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<DecisionProofs> {
    let rows: Vec<DecisionProof> = sqlx::query_as(
        "WITH modeled AS MATERIALIZED (
            SELECT array_position($3::text[],e.step_id) AS position, e.step_id,
                   d.execution_id,d.checkpoint_id,d.preparation_digest AS digest,
                   h.workflow_prepared#>>'{context,target,id}' AS target_id,
                   h.checkpoint#>>'{final_output,structured,body}' AS model_body,
                   e.committed_output,sha256(convert_to(e.committed_output::text,'UTF8')) AS output_digest
            FROM workflow_meta_review_decisions d
            JOIN workflow_executions e ON (e.company_id,e.run_id,e.id)=(d.company_id,d.run_id,d.execution_id)
            JOIN workflow_runs r ON (r.company_id,r.id)=(e.company_id,e.run_id)
            JOIN task_harness_runs h
              ON (h.company_id,h.workflow_run_id,h.workflow_execution_id,h.id)=(d.company_id,d.run_id,d.execution_id,d.checkpoint_id)
            WHERE (d.company_id,d.run_id)=($1,$2) AND e.step_id=ANY($3) AND e.completed_at IS NOT NULL
              AND h.state='completed' AND h.model_request_id IS NULL
              AND d.preparation_digest=sha256(convert_to(h.workflow_prepared::text,'UTF8'))
              AND h.workflow_prepared#>'{context,scheduled_for}'=r.input->'scheduled_for'
              AND h.workflow_prepared#>>'{context,target,object}'=CASE e.step_id WHEN 'analyze_set' THEN 'ad_set' ELSE 'ad' END
              AND h.workflow_prepared#>'{context,target,id}'=r.params->(CASE e.step_id WHEN 'analyze_set' THEN 'set_id' ELSE 'ad_id' END)
            LIMIT 3 FOR SHARE OF d,e,h
         ), skipped AS MATERIALIZED (
            SELECT CASE e.step_id WHEN 'unqualified_set' THEN 1 ELSE 2 END AS position, e.step_id,
                   e.id AS execution_id,NULL::uuid AS checkpoint_id,
                   sha256(convert_to(e.committed_output::text,'UTF8')) AS digest,
                   NULL::text AS target_id,NULL::text AS model_body,
                   NULL::jsonb AS committed_output,NULL::bytea AS output_digest
            FROM workflow_executions e JOIN workflow_runs r ON (r.company_id,r.id)=(e.company_id,e.run_id)
            WHERE (e.company_id,e.run_id)=($1,$2) AND e.step_id IN ('unqualified_set','unqualified_ad')
              AND e.completed_at IS NOT NULL
              AND e.committed_output->>'reason' IN ('target_evidence_mismatch','target_evidence_unavailable')
              AND e.committed_output->'scheduled_for'=r.input->'scheduled_for'
              AND e.committed_output->'target_id'=r.params->(CASE e.step_id WHEN 'unqualified_set' THEN 'set_id' ELSE 'ad_id' END)
              AND NOT EXISTS (SELECT FROM task_harness_runs h
                              WHERE (h.company_id,h.workflow_run_id,h.workflow_execution_id)=(e.company_id,e.run_id,e.id))
            LIMIT 3 FOR SHARE OF e
         )
         SELECT * FROM modeled UNION ALL SELECT * FROM skipped
         ORDER BY position,execution_id LIMIT 3",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(REVIEW_DECISIONS.as_slice())
    .fetch_all(db)
    .await?;
    if rows.len() != REVIEW_DECISIONS.len() {
        return Err(unavailable());
    }
    let mut digest = Sha256::new();
    let mut targets = [None; REVIEW_DECISIONS.len()];
    for (index, proof) in rows.into_iter().enumerate() {
        if proof.position != index as i32 + 1 {
            return Err(unavailable());
        }
        digest.update([
            proof.position as u8,
            u8::from(proof.checkpoint_id.is_some()),
        ]);
        digest.update(proof.step_id.as_bytes());
        digest.update(proof.execution_id.as_bytes());
        digest.update(proof.digest);
        if let Some(checkpoint) = proof.checkpoint_id {
            let body = proof.model_body.as_deref().ok_or_else(unavailable)?;
            if serde_json::from_str::<Value>(body).ok() != proof.committed_output
                || proof.committed_output.is_none()
            {
                return Err(unavailable());
            }
            let target = proof
                .target_id
                .as_deref()
                .and_then(|id| Uuid::parse_str(id).ok())
                .filter(|id| !id.is_nil())
                .ok_or_else(unavailable)?;
            targets[index] = Some(target);
            digest.update(checkpoint.as_bytes());
            digest.update(target.as_bytes());
            digest.update(proof.output_digest.ok_or_else(unavailable)?);
        }
    }
    Ok(DecisionProofs {
        digest: digest.finalize().to_vec(),
        targets,
    })
}
