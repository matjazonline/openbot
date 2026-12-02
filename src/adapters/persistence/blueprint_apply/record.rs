//! The `blueprint_applications` record: the key's fingerprint, its replay, the summary and the
//! row, and the administration operation id the apply's events carry (03A).
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::app_error::{AppError, AppResult};
use crate::application::blueprint::canonical;
use crate::application::blueprint::operation::{ChangePlan, Operation, Step};
use crate::application::ports::blueprint::{
    Application, ApplyCommand, ApplyOrigin, ApplyRefusal, SummaryOperation,
};
use crate::domain::workflow::CompanyId;

/// The summary's version tag (03A.4).
const SUMMARY_VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct Summary {
    version: u32,
    operations: Vec<SummaryOperation>,
}

/// The key's fingerprint: who applied which document, planned to which digest, where.
pub(super) fn fingerprint(command: &ApplyCommand) -> AppResult<String> {
    let origin = match &command.origin {
        ApplyOrigin::Person => json!("person"),
        ApplyOrigin::Agent(proposal) => json!({
            "agent": {
                "run": proposal.run,
                "invocation": proposal.invocation,
                "proposer": proposal.proposer.as_uuid(),
            }
        }),
    };
    canonical::digest_of(&json!({
        "format_version": 1,
        "origin": origin,
        "actor": command.actor.user_id(),
        "target": command.target.as_uuid(),
        "document_digest": command.document_digest,
        "plan_digest": command.plan_digest,
    }))
}

/// An application already recorded under the command's key.
#[derive(sqlx::FromRow)]
pub(super) struct Replay {
    id: Uuid,
    command_fingerprint: String,
    summary: Value,
}

impl Replay {
    /// The same command's application again, or a key conflict for another command.
    pub(super) fn answer(self, fingerprint: &str) -> AppResult<Result<Application, ApplyRefusal>> {
        if self.command_fingerprint != fingerprint {
            return Ok(Err(ApplyRefusal::KeyConflict));
        }
        Ok(Ok(Application {
            id: self.id,
            operations: decode_summary(self.summary)?,
            replayed: true,
        }))
    }
}

pub(super) async fn recorded_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    key: &str,
) -> AppResult<Option<Replay>> {
    Ok(sqlx::query_as(
        "SELECT id, command_fingerprint, summary FROM blueprint_applications \
         WHERE company_id = $1 AND command_key = $2",
    )
    .bind(company.as_uuid())
    .bind(key)
    .fetch_optional(&mut **tx)
    .await?)
}

fn decode_summary(summary: Value) -> AppResult<Vec<SummaryOperation>> {
    let decoded: Summary = serde_json::from_value(summary)
        .map_err(|error| AppError::Internal(format!("blueprint_applications.summary: {error}")))?;
    if decoded.version != SUMMARY_VERSION {
        return Err(AppError::Internal(format!(
            "blueprint_applications.summary: unknown version {}",
            decoded.version
        )));
    }
    Ok(decoded.operations)
}

/// Each step's kind and the names it touched; no texts.
pub(super) fn summary(steps: &[Step]) -> AppResult<Vec<SummaryOperation>> {
    steps
        .iter()
        .map(|step| {
            let value = serde_json::to_value(&step.operation).map_err(|error| {
                AppError::Internal(format!("plan serialization failed: {error}"))
            })?;
            let name = |key: &str| match value.get(key) {
                Some(Value::String(text)) => Some(text.clone()),
                Some(Value::Object(object)) => object
                    .values()
                    .next()
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                _ => None,
            };
            Ok(SummaryOperation {
                op: op_name(&step.operation)?,
                unit: name("unit"),
                slug: name("slug"),
            })
        })
        .collect()
}

pub(super) fn op_name(operation: &Operation) -> AppResult<String> {
    serde_json::to_value(operation)
        .ok()
        .and_then(|value| value.get("op").and_then(Value::as_str).map(str::to_owned))
        .ok_or_else(|| AppError::Internal("an operation has no kind".into()))
}

/// What the apply writes into its record besides the command and the plan.
pub(super) struct Written {
    pub(super) id: Uuid,
    pub(super) acting: String,
    pub(super) fingerprint: String,
    pub(super) operations: Vec<SummaryOperation>,
}

pub(super) async fn record_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &ApplyCommand,
    change: &ChangePlan,
    written: &Written,
) -> AppResult<()> {
    let summary = serde_json::to_value(Summary {
        version: SUMMARY_VERSION,
        operations: written.operations.clone(),
    })
    .map_err(|error| AppError::Internal(format!("summary serialization failed: {error}")))?;
    let proposal = match &command.origin {
        ApplyOrigin::Person => None,
        ApplyOrigin::Agent(proposal) => Some(proposal),
    };
    let inserted = sqlx::query(
        "INSERT INTO blueprint_applications (company_id, id, target_unit_id, target_label, \
             origin, actor_principal_id, actor_label, acting_role, command_key, \
             command_fingerprint, document_digest, plan_digest, summary, run_id, invocation_id, \
             proposer_principal_id, proposer_label) \
         SELECT $1, $2, department.id, department_audit_label(department.name), \
             CASE WHEN $11::uuid IS NULL THEN 'person' ELSE 'agent' END, \
             actor.id, actor.display_label, $4, $5, $6, $7, $8, $9, $11, $12, $13, $14 \
         FROM departments AS department \
         JOIN principals AS actor \
           ON actor.company_id = department.company_id AND actor.kind = 'person' \
          AND actor.user_id = $10 \
         WHERE department.company_id = $1 AND department.id = $3",
    )
    .bind(command.company.as_uuid())
    .bind(written.id)
    .bind(command.target.as_uuid())
    .bind(&written.acting)
    .bind(&command.key)
    .bind(&written.fingerprint)
    .bind(&change.document_digest)
    .bind(&change.plan_digest)
    .bind(summary)
    .bind(command.actor.user_id())
    .bind(proposal.map(|proposal| proposal.run))
    .bind(proposal.map(|proposal| proposal.invocation))
    .bind(proposal.map(|proposal| proposal.proposer.as_uuid()))
    .bind(proposal.map(|proposal| proposal.proposer_label.as_str()))
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if inserted != 1 {
        return Err(AppError::Internal(
            "the application's target or actor is gone".into(),
        ));
    }
    Ok(())
}

/// The administration history's operation id for this transaction (03A.3); `""` clears it.
pub(super) async fn set_operation_on(
    tx: &mut Transaction<'_, Postgres>,
    id: &str,
) -> AppResult<()> {
    sqlx::query("SELECT set_config('openbot.administration_operation', $1, true)")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The newest applications to `unit` (06A.5), newest first.
pub(crate) async fn applications(
    pool: &sqlx::PgPool,
    company: CompanyId,
    unit: crate::entities::department::DepartmentId,
) -> AppResult<Vec<crate::application::ports::blueprint::AppliedDocument>> {
    let rows: Vec<(chrono::DateTime<chrono::Utc>, String, Option<String>, Value)> = sqlx::query_as(
        "SELECT created_at, actor_label, proposer_label, summary FROM blueprint_applications \
         WHERE company_id = $1 AND target_unit_id = $2 ORDER BY created_at DESC, id LIMIT $3",
    )
    .bind(company.as_uuid())
    .bind(unit.as_uuid())
    .bind(crate::application::ports::blueprint::MAX_LISTED_APPLICATIONS as i64)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|(applied_at, actor_label, proposer_label, summary)| {
            Ok(crate::application::ports::blueprint::AppliedDocument {
                applied_at,
                actor_label,
                proposer_label,
                operations: decode_summary(summary)?,
            })
        })
        .collect()
}
