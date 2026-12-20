//! Admission and fold feasibility for the analyst's bounded gather input.
use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
};

use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::apply::{parse_scope, scope_to_json};
use crate::{
    adapters::persistence::{
        learning::fold::{fold_scope_is_public_on, fold_target_unit_on},
        workflow::{learning_signals::truncate_utf8_bytes, source_metadata::WorkflowSources},
    },
    application::{learning::limits, workflow::learning_steps::LearningStepError},
    domain::{
        entities::{
            access_level::AccessLevel,
            department::DepartmentId,
            learning::LearningScope,
            skill::{MAX_LAYER_SKILLS_PER_TARGET, MAX_MODEL_ONLY_STEP_SKILL_BYTES},
        },
        workflow::{CompanyId, ContextLimits, RunId, validate_context_value},
    },
};

pub(super) struct Projection {
    pub output: Value,
    pub level: AccessLevel,
}

// The managed workflow wraps gather in a decision input and serializes that
// input into the analyst prompt. Leave space for the schema, prompt and reply.
const MAX_ANALYST_GATHER_BYTES: usize = 96 * 1024;
#[derive(Default)]
struct ScopeInputs {
    metadata: Option<Value>,
    cap: Option<Value>,
    learnings: Vec<Value>,
}

impl ScopeInputs {
    fn due(&self, scope: &LearningScope) -> bool {
        let examples = self
            .learnings
            .iter()
            .filter(|row| row["kind"] == "example")
            .count();
        let rules = self.learnings.len() - examples;
        match scope {
            LearningScope::Department { .. } => {
                limits::is_fold_due(rules, limits::MAX_DEPARTMENT_RULES)
            }
            LearningScope::Desk { .. } => limits::is_fold_due(rules, limits::MAX_DESK_RULES),
            LearningScope::Step { .. } => {
                limits::is_fold_due(rules, limits::MAX_STEP_RULES)
                    || limits::is_fold_due(examples, limits::MAX_STEP_EXAMPLES)
            }
        }
    }

    fn level(&self) -> Result<AccessLevel, LearningStepError> {
        self.learnings
            .iter()
            .try_fold(AccessLevel::PUBLIC, |max, row| {
                let raw = row["access_level"]
                    .as_i64()
                    .and_then(|n| i16::try_from(n).ok());
                let level = raw
                    .and_then(|n| AccessLevel::try_from(n).ok())
                    .ok_or(LearningStepError::InvalidInput)?;
                Ok(max.max(level))
            })
    }

    fn minimum_fold_bytes(&self) -> usize {
        // A model-only example needs its input and label preserved. A rule can
        // be condensed, but the replacement still needs a nonempty skill body.
        self.learnings
            .iter()
            .map(|row| {
                if row["kind"] == "example" {
                    row["text"].as_str().map_or(0, str::len)
                        + row["label"].as_str().map_or(0, str::len)
                        + 1
                } else {
                    1
                }
            })
            .min()
            .unwrap_or(1)
    }
}

fn take_array(value: &mut Value) -> Vec<Value> {
    match std::mem::take(value) {
        Value::Array(rows) => rows,
        _ => Vec::new(),
    }
}

fn collect_scopes(
    output: &mut Value,
    department: DepartmentId,
) -> HashMap<LearningScope, ScopeInputs> {
    let mut scopes = HashMap::<_, ScopeInputs>::new();
    scopes
        .entry(LearningScope::Department {
            department_id: department,
        })
        .or_default();
    for row in take_array(&mut output["learnings"]) {
        if let Ok(scope) = parse_scope(row.get("scope")) {
            scopes.entry(scope).or_default().learnings.push(row);
        }
    }
    for (name, kind, id) in [("desks", "desk", "id"), ("steps", "step", "workflow_id")] {
        for row in take_array(&mut output[name]) {
            if let Some(scope) = metadata_scope(&row, kind, id) {
                scopes.entry(scope).or_default().metadata = Some(row);
            }
        }
        for cap in take_array(&mut output["caps"][name]) {
            let id = if kind == "desk" { "channel_id" } else { id };
            if let Some(scope) = metadata_scope(&cap, kind, id) {
                scopes.entry(scope).or_default().cap = Some(cap);
            }
        }
        output[name] = json!([]);
        output["caps"][name] = json!([]);
    }
    output["learnings"] = json!([]);
    output["caps"]["department_rules"]["fold_due"] = json!(false);
    scopes
}

fn metadata_scope(row: &Value, kind: &str, id: &str) -> Option<LearningScope> {
    let uuid = Uuid::parse_str(row[id].as_str()?).ok()?;
    match kind {
        "desk" => Some(LearningScope::Desk { channel_id: uuid }),
        "step" => Some(LearningScope::Step {
            workflow_id: crate::domain::workflow::WorkflowId::new(uuid),
            step_key: row["step_key"].as_str()?.to_owned(),
        }),
        _ => None,
    }
}

fn prioritized_scopes(signals: &Value) -> HashSet<LearningScope> {
    signals
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|row| {
            [
                metadata_scope(row, "desk", "channel_id"),
                metadata_scope(row, "step", "workflow_id"),
            ]
            .into_iter()
            .flatten()
        })
        .collect()
}

fn fits(value: &Value, budget: ContextLimits) -> bool {
    validate_context_value(value, budget).is_ok()
        && serde_json::to_vec(value).is_ok_and(|bytes| bytes.len() <= budget.output_bytes)
}

fn clip_signals(output: &mut Value, budget: ContextLimits) -> Result<(), LearningStepError> {
    let original = output["signals"].clone();
    let mut limit = limits::MAX_GATHER_SIGNAL_TEXT_BYTES;
    loop {
        let mut clipped = 0;
        for (row, source) in output["signals"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .zip(original.as_array().into_iter().flatten())
        {
            for field in ["text", "reason"] {
                if let Some(text) = source[field].as_str()
                    && text.len() > limit
                {
                    row[field] = json!(truncate_utf8_bytes(text, limit));
                    clipped += 1;
                }
            }
        }
        output["clipped_signal_fields"] = json!(clipped);
        if fits(output, budget) {
            break;
        }
        if limit == 0 {
            return Err(LearningStepError::InvalidInput);
        }
        limit /= 2;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn project_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    run: RunId,
    department: DepartmentId,
    mut output: Value,
    workflow_limits: ContextLimits,
    ceiling: AccessLevel,
    floor: AccessLevel,
    claimed_level: AccessLevel,
    sources: &WorkflowSources,
) -> Result<Projection, LearningStepError> {
    let budget = ContextLimits {
        output_bytes: (workflow_limits.output_bytes / 2).min(MAX_ANALYST_GATHER_BYTES),
        work_nodes: workflow_limits.work_nodes / 2,
    };
    let priority = prioritized_scopes(&output["signals"]);
    let mut scopes: Vec<_> = collect_scopes(&mut output, department)
        .into_iter()
        .collect();
    scopes.sort_by_cached_key(|(scope, input)| {
        let mut order = DefaultHasher::new();
        run.hash(&mut order);
        scope.hash(&mut order);
        (
            !priority.contains(scope),
            !input.due(scope),
            order.finish(),
            scope_to_json(scope).to_string(),
        )
    });
    let already_omitted = output["omitted_scopes"].as_u64().unwrap_or(0);
    output["omitted_scopes"] = json!(already_omitted + scopes.len() as u64);
    clip_signals(&mut output, budget)?;

    let mut level = claimed_level;
    let mut offers = Vec::new();
    for (scope, input) in &scopes {
        if admit_scope(&mut output, scope, input, budget) {
            level = level.max(input.level()?);
            if input.due(scope) {
                offers.push((scope, input));
            }
        }
    }
    let mut public_offers = Vec::new();
    let mut ready = false;
    for (scope, input) in offers {
        let ids = input
            .learnings
            .iter()
            .filter_map(|row| row["id"].as_str()?.parse::<Uuid>().ok());
        if super::declines::set_declined_on(tx, company, department, scope, ids).await? {
            continue;
        }
        if fold_scope_is_public_on(tx, company, scope).await? {
            public_offers.push((scope, input));
            continue;
        }
        ready |= offer_fold_on(
            tx,
            company,
            department,
            scope,
            input,
            &mut output,
            budget,
            ceiling,
            &mut level,
            sources,
        )
        .await?;
    }
    if level.max(floor) == AccessLevel::PUBLIC {
        for (scope, input) in public_offers {
            ready |= offer_fold_on(
                tx,
                company,
                department,
                scope,
                input,
                &mut output,
                budget,
                AccessLevel::PUBLIC,
                &mut level,
                sources,
            )
            .await?;
        }
    }
    if !ready && output["signals"].as_array().is_some_and(Vec::is_empty) {
        output["state"] = json!("empty");
        output["learnings"] = json!([]);
        output["fold_skills"] = json!([]);
        level = claimed_level;
    }
    Ok(Projection { output, level })
}

fn admit_scope(
    output: &mut Value,
    scope: &LearningScope,
    input: &ScopeInputs,
    budget: ContextLimits,
) -> bool {
    let mut next;
    let mut cap;
    let group = match scope {
        LearningScope::Department { .. } => None,
        LearningScope::Desk { .. } => Some(("desks", limits::MAX_GATHER_DESKS)),
        LearningScope::Step { .. } => Some(("steps", limits::MAX_GATHER_STEPS)),
    };
    if let Some((group, limit)) = group {
        let (Some(metadata), Some(usage)) = (&input.metadata, &input.cap) else {
            return false;
        };
        if len(&output[group]) >= limit || len(&metadata["labels"]) > limits::MAX_GATHER_STEP_LABELS
        {
            return false;
        }
        next = metadata.clone();
        cap = usage.clone();
        cap["fold_due"] = json!(false);
    } else {
        next = Value::Null;
        cap = Value::Null;
    }
    let start = len(&output["learnings"]);
    if start + input.learnings.len() > limits::MAX_GATHER_LEARNINGS {
        return false;
    }
    extend(&mut output["learnings"], input.learnings.iter().cloned());
    if let Some((group, _)) = group {
        extend(&mut output[group], [std::mem::take(&mut next)]);
        extend(&mut output["caps"][group], [std::mem::take(&mut cap)]);
    }
    if fits(output, budget) {
        let omitted = output["omitted_scopes"].as_u64().unwrap_or(0);
        output["omitted_scopes"] = json!(omitted.saturating_sub(1));
        return true;
    }
    output["learnings"].as_array_mut().unwrap().truncate(start);
    if let Some((group, _)) = group {
        output[group].as_array_mut().unwrap().pop();
        output["caps"][group].as_array_mut().unwrap().pop();
    }
    false
}

fn len(value: &Value) -> usize {
    value.as_array().map_or(0, Vec::len)
}

fn extend(value: &mut Value, rows: impl IntoIterator<Item = Value>) {
    value.as_array_mut().expect("gather array").extend(rows);
}

#[derive(sqlx::FromRow)]
struct Attachment {
    revision_id: Uuid,
    bytes: i32,
    level: i16,
    editable: bool,
}

#[allow(clippy::too_many_arguments)]
async fn offer_fold_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
    scope: &LearningScope,
    input: &ScopeInputs,
    output: &mut Value,
    budget: ContextLimits,
    ceiling: AccessLevel,
    level: &mut AccessLevel,
    sources: &WorkflowSources,
) -> Result<bool, LearningStepError> {
    let owner = fold_target_unit_on(tx, company, scope).await?;
    // A new skill must belong to a unit whose skills reach the managed layer.
    let may_create: bool = sqlx::query_scalar("SELECT public.unit_reaches($1, $2, $3)")
        .bind(company.as_uuid())
        .bind(department.as_uuid())
        .bind(owner)
        .fetch_one(&mut **tx)
        .await?;
    let attachments = load_attachments_on(tx, company, department, scope).await?;
    let step_limit = match scope {
        LearningScope::Step {
            workflow_id,
            step_key,
        } if sources.is_model_only(workflow_id.as_uuid(), step_key) => {
            Some(MAX_MODEL_ONLY_STEP_SKILL_BYTES)
        }
        _ => None,
    };
    let total: usize = attachments.iter().map(|a| a.bytes as usize).sum();
    let minimum = input.minimum_fold_bytes();
    let may_create = may_create
        && attachments.len() < MAX_LAYER_SKILLS_PER_TARGET
        && step_limit.is_none_or(|cap| minimum <= cap.saturating_sub(total));
    let mut may_replace = false;
    for target in attachments {
        let target_level =
            AccessLevel::try_from(target.level).map_err(|_| LearningStepError::InvalidInput)?;
        if !target.editable
            || target_level > ceiling
            || step_limit
                .is_some_and(|cap| minimum > cap.saturating_sub(total - target.bytes as usize))
            || len(&output["fold_skills"]) >= limits::MAX_GATHER_FOLD_SKILLS
            || serde_json::to_vec(output).map_or(true, |v| {
                v.len() + target.bytes as usize > budget.output_bytes
            })
        {
            continue;
        }
        let body = load_target_on(tx, company, scope, target.revision_id).await?;
        extend(&mut output["fold_skills"], [body]);
        if fits(output, budget) {
            *level = (*level).max(target_level);
            may_replace = true;
        } else {
            output["fold_skills"].as_array_mut().unwrap().pop();
        }
    }
    if may_create || may_replace {
        mark_due(output, scope);
        Ok(true)
    } else {
        Ok(false)
    }
}

fn mark_due(output: &mut Value, scope: &LearningScope) {
    match scope {
        LearningScope::Department { .. } => {
            output["caps"]["department_rules"]["fold_due"] = json!(true)
        }
        LearningScope::Desk { .. } | LearningScope::Step { .. } => {
            let (group, id) = match scope {
                LearningScope::Desk { .. } => ("desks", "channel_id"),
                _ => ("steps", "workflow_id"),
            };
            for cap in output["caps"][group].as_array_mut().into_iter().flatten() {
                if metadata_scope(cap, scope.kind_str(), id).as_ref() == Some(scope) {
                    cap["fold_due"] = json!(true);
                    break;
                }
            }
        }
    }
}

async fn load_attachments_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    department: DepartmentId,
    scope: &LearningScope,
) -> Result<Vec<Attachment>, LearningStepError> {
    let (id, step) = match scope {
        LearningScope::Department { department_id } => (department_id.as_uuid(), None),
        LearningScope::Desk { channel_id } => (*channel_id, None),
        LearningScope::Step {
            workflow_id,
            step_key,
        } => (workflow_id.as_uuid(), Some(step_key.as_str())),
    };
    Ok(sqlx::query_as(
        "SELECT revision.id AS revision_id,
                octet_length(revision.instructions) AS bytes, revision.access_level::smallint AS level,
                COALESCE(skill.unit_id = $5 AND cardinality(revision.required_tools) = 0 AND
                    NOT EXISTS (SELECT 1 FROM layer_skills AS other
                        WHERE other.company_id = attachment.company_id AND other.skill_id = attachment.skill_id
                          AND other.id <> attachment.id), false) AS editable
           FROM layer_skills AS attachment
           JOIN skills AS skill ON skill.company_id = attachment.company_id AND skill.id = attachment.skill_id
           JOIN skill_revisions AS revision ON revision.id = skill.current_revision_id
          WHERE attachment.company_id = $1 AND attachment.layer = $2
            AND CASE $2 WHEN 'department' THEN attachment.department_id = $3
                WHEN 'desk' THEN attachment.channel_id = $3
                WHEN 'step' THEN attachment.workflow_id = $3 AND attachment.step_key = $4
                ELSE false END
          ORDER BY attachment.position, attachment.id",
    )
    .bind(company.as_uuid()).bind(scope.kind_str()).bind(id).bind(step).bind(department.as_uuid())
    .fetch_all(&mut **tx).await?)
}

async fn load_target_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    scope: &LearningScope,
    revision: Uuid,
) -> Result<Value, LearningStepError> {
    let mut body: Value = sqlx::query_scalar(
        "SELECT jsonb_build_object('skill_id', skill.id, 'revision_id', revision.id,
                'revision_number', revision.number, 'slug', skill.slug, 'name', revision.name,
                'description', revision.description, 'instructions', revision.instructions)
           FROM skill_revisions AS revision
           JOIN skills AS skill ON skill.company_id = revision.company_id AND skill.id = revision.skill_id
          WHERE revision.company_id = $1 AND revision.id = $2",
    ).bind(company.as_uuid()).bind(revision).fetch_one(&mut **tx).await?;
    body["scope"] = scope_to_json(scope);
    Ok(body)
}
