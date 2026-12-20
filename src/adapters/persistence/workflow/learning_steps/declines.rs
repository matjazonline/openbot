//! Declines are recorded from an accepted managed decision and its gather receipt.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{
    ScopeBinds,
    apply::{fold_identity, parse_scope, scope_to_json},
};
use crate::{
    app_error::AppResult,
    application::workflow::{activation::ActivationRequest, decisions::SubmitDecision},
    domain::{
        entities::{access_level::AccessLevel, department::DepartmentId, learning::LearningScope},
        workflow::CompanyId,
    },
};

fn digest(ids: impl IntoIterator<Item = Uuid>) -> Vec<u8> {
    let ids: BTreeSet<_> = ids.into_iter().collect();
    let mut digest = Sha256::new();
    for id in ids {
        digest.update(id.as_bytes());
    }
    digest.finalize().to_vec()
}

async fn active_ids_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    scope: &LearningScope,
    ceiling: i16,
) -> AppResult<Vec<Uuid>> {
    let scope = ScopeBinds::of(scope);
    Ok(sqlx::query_scalar(
        "SELECT id FROM learnings
          WHERE company_id = $1 AND state = 'active' AND access_level <= $2 AND scope = $3
            AND CASE $3 WHEN 'department' THEN department_id = $4
                WHEN 'desk' THEN channel_id = $5
                WHEN 'step' THEN workflow_id = $6 AND step_key = $7 ELSE false END",
    )
    .bind(company.as_uuid())
    .bind(ceiling)
    .bind(scope.kind)
    .bind(scope.department_id)
    .bind(scope.channel_id)
    .bind(scope.workflow_id)
    .bind(scope.step_key)
    .fetch_all(&mut **tx)
    .await?)
}

async fn declined_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
    scope: &LearningScope,
    active: Vec<u8>,
    absorbed: Option<Vec<u8>>,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM learning_fold_declines
          WHERE company_id = $1 AND department_id = $2 AND scope = $3 AND active_digest = $4
            AND ($5::bytea IS NULL OR absorbed_digest = $5))",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .bind(scope_to_json(scope))
    .bind(active)
    .bind(absorbed)
    .fetch_one(&mut **tx)
    .await?)
}

pub(super) async fn set_declined_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
    scope: &LearningScope,
    active: impl IntoIterator<Item = Uuid>,
) -> AppResult<bool> {
    declined_on(tx, company, department, scope, digest(active), None).await
}

pub(super) async fn fold_declined_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
    scope: &LearningScope,
    ceiling: AccessLevel,
    absorbed: impl IntoIterator<Item = Uuid>,
) -> AppResult<bool> {
    let absorbed = digest(absorbed);
    let active = active_ids_on(tx, company, scope, ceiling.as_i16()).await?;
    declined_on(
        tx,
        company,
        department,
        scope,
        digest(active),
        Some(absorbed),
    )
    .await
}

fn declined_folds<'a>(proposal: &'a Value, command: &SubmitDecision) -> Vec<&'a Value> {
    let Some(folds) = proposal["folds"].as_array() else {
        return Vec::new();
    };
    if command.choice == "reject" {
        return folds.iter().collect();
    }
    if command.choice != "approve" {
        return Vec::new();
    }
    let mut kept = BTreeMap::<_, usize>::new();
    for fold in command.data["folds"].as_array().into_iter().flatten() {
        if fold["keep"] != false
            && let Some(identity) = fold_identity(fold)
        {
            *kept.entry(identity).or_default() += 1;
        }
    }
    folds
        .iter()
        .filter(|fold| {
            let matched = fold_identity(fold).and_then(|identity| kept.get_mut(&identity));
            if let Some(count) = matched.filter(|count| **count > 0) {
                *count -= 1;
                false
            } else {
                true
            }
        })
        .collect()
}

pub(in crate::adapters::persistence::workflow) async fn record_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActivationRequest,
    command: &SubmitDecision,
    proposal: Option<&Value>,
) -> AppResult<()> {
    let Some(proposal) = proposal.filter(|proposal| proposal["kind"] == "learning_review") else {
        return Ok(());
    };
    let declined = declined_folds(proposal, command);
    if declined.is_empty() {
        return Ok(());
    }
    let Some((department, ceiling, learnings)) = sqlx::query_as::<_, (Uuid, i16, Value)>(
        "SELECT desk.department_id, receipt.gather_read_ceiling::smallint,
                receipt.output->'learnings'
           FROM learning_step_receipts AS receipt
           JOIN workflow_runs AS run ON run.company_id = receipt.company_id AND run.id = receipt.run_id
           JOIN channels AS desk ON desk.company_id = run.company_id AND desk.id = run.channel_id
           JOIN workflow_executions AS execution ON execution.company_id = receipt.company_id
                AND execution.run_id = receipt.run_id AND execution.id = receipt.execution_id
          WHERE receipt.company_id = $1 AND receipt.run_id = $2 AND receipt.step_kind = 'learning.gather'
            AND receipt.gather_read_ceiling IS NOT NULL AND receipt.output->>'state' = 'ready'
          ORDER BY execution.activation DESC LIMIT 1",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).fetch_optional(&mut **tx).await? else {
        return Ok(());
    };
    for fold in declined {
        record_fold_on(tx, scope.company, department, ceiling, &learnings, fold).await?;
    }
    Ok(())
}

async fn record_fold_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: Uuid,
    ceiling: i16,
    learnings: &Value,
    fold: &Value,
) -> AppResult<()> {
    let Ok(scope) = parse_scope(fold.get("scope")) else {
        return Ok(());
    };
    let scoped_ids: BTreeSet<Uuid> = learnings
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| {
            parse_scope(row.get("scope"))
                .as_ref()
                .is_ok_and(|offered| offered == &scope)
        })
        .filter_map(|row| row["id"].as_str()?.parse().ok())
        .collect();
    let absorbed: BTreeSet<Uuid> = fold["absorbs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str()?.parse().ok())
        .collect();
    if absorbed.is_empty() || !absorbed.is_subset(&scoped_ids) {
        return Ok(());
    }
    let current: BTreeSet<_> = active_ids_on(tx, company, &scope, ceiling)
        .await?
        .into_iter()
        .collect();
    if scoped_ids != current {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO learning_fold_declines
            (company_id, department_id, scope, active_digest, absorbed_digest)
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
    )
    .bind(company.as_uuid())
    .bind(department)
    .bind(scope_to_json(&scope))
    .bind(digest(scoped_ids))
    .bind(digest(absorbed))
    .execute(&mut **tx)
    .await?;
    Ok(())
}
