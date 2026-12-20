//! `learning.gather` transactional handler (`plan/.archive/feedback-learning/03` Batch A).
use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{
    ensure_live, frozen_inputs_on, gather_sources, load_receipt_on, lock_fenced_facts,
    resolve_run_desk_on, save_receipt_on,
};
use crate::adapters::persistence::workflow::{
    knowledge, memory_steps, persistence_bound::WriteBound, source_metadata::WorkflowSources,
};
use crate::application::learning::limits;
use crate::application::workflow::{
    activation::input_dependencies,
    authoring::extract_model_step_labels_from_str,
    learning_steps::{GATHER_KIND, LearningStepError},
    lease::ClaimedWorkflow,
    polling::WorkflowStepKind,
    publication::PublishedBundle,
    registry::ModelStep,
};
use crate::domain::{
    entities::{
        access_level::AccessLevel,
        department::{DepartmentId, MAX_DEPARTMENT_DEPTH},
    },
    workflow::{CompanyId, RunId, StepId},
};

pub(super) async fn gather_on(
    tx: &mut Transaction<'_, Postgres>,
    claim: &ClaimedWorkflow,
    bound: &WriteBound,
) -> Result<Value, LearningStepError> {
    let scope = claim.fence.scope;
    let has_receipt: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM learning_step_receipts
          WHERE company_id = $1 AND run_id = $2 AND execution_id = $3)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    let sources = if has_receipt {
        WorkflowSources::default()
    } else {
        let desk = resolve_run_desk_on(tx, scope.company, scope.run).await?;
        gather_sources::prefetch_on(tx, scope.company, scope.run, desk.department_id).await?
    };
    let facts = lock_fenced_facts(tx, claim, bound).await?;
    let desk_scope = resolve_run_desk_on(&mut *tx, scope.company, scope.run).await?;

    if let Some(receipt) =
        load_receipt_on(&mut *tx, scope.company, scope.run, scope.execution).await?
    {
        if receipt.raised_content_level > 0 {
            let level = AccessLevel::try_from(receipt.raised_content_level)
                .map_err(|_| LearningStepError::InvalidInput)?;
            knowledge::raise_content_level_on(tx, scope.company, scope.run, level).await?;
        }
        ensure_live(&mut *tx, claim, bound).await?;
        return Ok(receipt.output);
    }

    let inputs = frozen_inputs_on(tx, &facts, claim, &WorkflowStepKind(GATHER_KIND.into())).await?;
    let max_signals = inputs
        .get("max_signals")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .filter(|v| (1..=limits::MAX_GATHER_SIGNALS).contains(v))
        .ok_or(LearningStepError::InvalidInput)?;

    let dept_id = desk_scope.department_id;

    // 1. One pass per department: lock D's row FOR UPDATE.
    #[derive(sqlx::FromRow)]
    struct DeptLock {
        archived: bool,
        learning_pass_run_id: Option<Uuid>,
        parent_id: Option<Uuid>,
    }
    let Some(dept) = sqlx::query_as::<_, DeptLock>(
        "SELECT (archived_at IS NOT NULL) AS archived, \
                learning_pass_run_id, \
                parent_id \
           FROM departments \
          WHERE company_id = $1 AND id = $2 \
          FOR UPDATE",
    )
    .bind(scope.company.as_uuid())
    .bind(dept_id.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Err(LearningStepError::ScopeUnavailable);
    };
    if dept.archived {
        return Err(LearningStepError::ScopeUnavailable);
    }

    let review_deadline: DateTime<Utc> =
        sqlx::query_scalar("SELECT clock_timestamp() + interval '7 days'")
            .fetch_one(&mut **tx)
            .await?;
    let review_deadline_str = review_deadline.to_rfc3339_opts(SecondsFormat::Secs, true);

    if let Some(other_run) = dept.learning_pass_run_id
        && other_run != scope.run.as_uuid()
    {
        let other_active: Option<bool> = sqlx::query_scalar(
            "SELECT state IN ('queued', 'running', 'waiting') \
               FROM workflow_runs \
              WHERE company_id = $1 AND id = $2",
        )
        .bind(scope.company.as_uuid())
        .bind(other_run)
        .fetch_optional(&mut **tx)
        .await?;
        if other_active == Some(true) {
            let output = minimal_output(
                "busy",
                dept_id,
                &desk_scope.department_name,
                None,
                &review_deadline_str,
                0,
            );
            save_receipt_on(
                &mut *tx,
                scope.company,
                scope.run,
                scope.execution,
                GATHER_KIND,
                &output,
                AccessLevel::PUBLIC,
            )
            .await?;
            ensure_live(&mut *tx, claim, bound).await?;
            return Ok(output);
        }
    }

    // Record this run as the department's active/latest pass.
    sqlx::query(
        "UPDATE departments \
            SET learning_pass_run_id = $3 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(scope.company.as_uuid())
    .bind(dept_id.as_uuid())
    .bind(scope.run.as_uuid())
    .execute(&mut **tx)
    .await?;

    // 2. Return signals claimed by a finished pass. Only an uncompleted managed review
    // counts as a deferral.
    let deferred: Vec<(Uuid, i16, bool, bool)> = sqlx::query_as(
        "SELECT signal.id, signal.deferrals, EXISTS ( \
                SELECT 1 FROM learning_step_receipts AS receipt \
                 WHERE receipt.company_id = signal.company_id AND receipt.run_id = signal.pass_run_id \
                   AND receipt.step_kind = 'learning.apply' \
                   AND receipt.output->'refused_signal_ids' ? signal.id::text) AS refused, \
                EXISTS (SELECT 1 FROM workflow_follow_decisions AS review \
                  JOIN workflow_decisions AS decision ON decision.company_id = review.company_id \
                   AND decision.run_id = review.run_id AND decision.execution_id = review.execution_id \
                   AND decision.id = review.decision_id \
                  JOIN workflow_waits AS wait ON wait.company_id = decision.company_id \
                   AND wait.run_id = decision.run_id AND wait.execution_id = decision.execution_id \
                   AND wait.id = decision.wait_id \
                 WHERE review.company_id = signal.company_id AND review.run_id = signal.pass_run_id \
                   AND review.context_department_id = signal.department_id \
                   AND review.selection->>'learning_managers' = 'true' \
                   AND decision.submitted_at IS NULL AND wait.state IN ('expired', 'cancelled')) AS deferred \
           FROM learning_signals AS signal \
           LEFT JOIN workflow_runs AS pass_run \
             ON pass_run.company_id = signal.company_id \
            AND pass_run.id = signal.pass_run_id \
          WHERE signal.company_id = $1 \
            AND signal.department_id = $2 \
            AND signal.state = 'claimed' \
            AND signal.pass_run_id <> $3 \
            AND (pass_run.id IS NULL OR pass_run.state NOT IN ('queued', 'running', 'waiting')) \
          ORDER BY signal.created_at ASC, signal.id ASC \
          FOR UPDATE OF signal",
    )
    .bind(scope.company.as_uuid())
    .bind(dept_id.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_all(&mut **tx)
    .await?;

    let mut deferral_dropped: i64 = 0;
    for (sig_id, current_deferrals, refused, review_ended) in deferred {
        let next_deferrals = if refused {
            0
        } else {
            current_deferrals.saturating_add(i16::from(review_ended))
        };
        if next_deferrals >= limits::MAX_SIGNAL_DEFERRALS {
            deferral_dropped += 1;
            sqlx::query(
                "UPDATE learning_signals \
                    SET state = 'dropped', \
                        deferrals = $3, \
                        handled_at = clock_timestamp() \
                  WHERE company_id = $1 AND id = $2",
            )
            .bind(scope.company.as_uuid())
            .bind(sig_id)
            .bind(next_deferrals)
            .execute(&mut **tx)
            .await?;
        } else {
            sqlx::query(
                "UPDATE learning_signals \
                    SET state = 'pending', \
                        pass_run_id = NULL, \
                        queued_at = CASE WHEN $4 THEN clock_timestamp() ELSE queued_at END, \
                        deferrals = $3 \
                  WHERE company_id = $1 AND id = $2",
            )
            .bind(scope.company.as_uuid())
            .bind(sig_id)
            .bind(next_deferrals)
            .bind(refused)
            .execute(&mut **tx)
            .await?;
        }
    }

    // 3. Read ceiling, skipped_above_level, and claim up to max_signals pending signals.
    let read_ceiling = memory_steps::read_ceiling_for(tx, claim.fence).await?;

    let skipped_above_level: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint \
           FROM learning_signals \
          WHERE company_id = $1 \
            AND department_id = $2 \
            AND state = 'pending' \
            AND access_level > $3::smallint",
    )
    .bind(scope.company.as_uuid())
    .bind(dept_id.as_uuid())
    .bind(read_ceiling.as_i16())
    .fetch_one(&mut **tx)
    .await?;

    sqlx::query(
        "UPDATE departments \
            SET learning_last_skipped_above_level = $3, \
                learning_review_signals_dropped = learning_review_signals_dropped + $4 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(scope.company.as_uuid())
    .bind(dept_id.as_uuid())
    .bind(i32::try_from(skipped_above_level).unwrap_or(i32::MAX))
    .bind(deferral_dropped)
    .execute(&mut **tx)
    .await?;

    #[derive(sqlx::FromRow)]
    struct ClaimedSignalRow {
        id: Uuid,
        kind: String,
        text: String,
        reason: Option<String>,
        scope_hint: Option<String>,
        expected_label: Option<String>,
        channel_id: Uuid,
        workflow_id: Option<Uuid>,
        step_key: Option<String>,
        external: bool,
        content_exact: bool,
        access_level: i16,
        deferrals: i16,
        queued_at: DateTime<Utc>,
        created_at: DateTime<Utc>,
    }

    let claimed: Vec<ClaimedSignalRow> = sqlx::query_as(
        "WITH picked AS ( \
             SELECT id \
               FROM learning_signals \
              WHERE company_id = $1 \
                AND department_id = $2 \
                AND state = 'pending' \
                AND access_level <= $3::smallint \
              ORDER BY queued_at ASC, id ASC \
              LIMIT $4 \
              FOR UPDATE SKIP LOCKED \
         ) \
         UPDATE learning_signals AS signal \
            SET state = 'claimed', \
                pass_run_id = $5 \
           FROM picked \
          WHERE signal.company_id = $1 \
            AND signal.id = picked.id \
         RETURNING signal.id, signal.kind, signal.text, signal.reason, signal.scope_hint, \
                   signal.expected_label, signal.channel_id, signal.workflow_id, signal.step_key, \
                   signal.external, signal.access_level::smallint AS access_level, \
                   signal.content_exact, \
                   signal.deferrals, signal.queued_at, signal.created_at",
    )
    .bind(scope.company.as_uuid())
    .bind(dept_id.as_uuid())
    .bind(read_ceiling.as_i16())
    .bind(i64::try_from(max_signals).unwrap_or(25))
    .bind(scope.run.as_uuid())
    .fetch_all(&mut **tx)
    .await?;

    let parent_json = load_parent_department_on(tx, scope.company, dept.parent_id).await?;

    // Keep the claim order when returning rows from the update.
    let mut claimed = claimed;
    claimed.sort_by(|a, b| a.queued_at.cmp(&b.queued_at).then_with(|| a.id.cmp(&b.id)));

    let mut max_level = AccessLevel::PUBLIC;
    let mut signal_steps: BTreeSet<(Uuid, String)> = BTreeSet::new();
    let mut signals_json = Vec::with_capacity(claimed.len());
    for row in &claimed {
        let level =
            AccessLevel::try_from(row.access_level).map_err(|_| LearningStepError::InvalidInput)?;
        if level > max_level {
            max_level = level;
        }
        if let (Some(wf_id), Some(step_key)) = (row.workflow_id, row.step_key.as_deref()) {
            signal_steps.insert((wf_id, step_key.to_owned()));
        }
        signals_json.push(json!({
            "id": row.id.to_string(),
            "kind": row.kind,
            "text": row.text,
            "reason": row.reason,
            "scope_hint": row.scope_hint,
            "expected_label": row.expected_label,
            "channel_id": row.channel_id.to_string(),
            "workflow_id": row.workflow_id.map(|id| id.to_string()),
            "step_key": row.step_key,
            "external": row.external,
            "content_exact": row.content_exact,
            "access_level": row.access_level,
            "deferrals": row.deferrals,
            "created_at": row.created_at.to_rfc3339_opts(SecondsFormat::Secs, true),
        }));
    }

    // 4. Load desks and discover bound active steps that hold active learnings so scopes near a
    // cap or holding idle learnings are always evaluated (`05` Batch B #1, C #2).
    #[derive(sqlx::FromRow)]
    struct DeskRow {
        id: Uuid,
        slug: String,
        name: String,
        effective_mode: String,
        access_mode: String,
        total: i64,
    }
    let desk_rows: Vec<DeskRow> = sqlx::query_as(
        "SELECT channel.id, \
                COALESCE(addr.slug::text, channel.id::text) AS slug, \
                channel.name, \
                public.learning_mode_effective(channel.company_id, channel.id) AS effective_mode, \
                channel.access_mode, count(*) OVER () AS total \
           FROM channels AS channel \
           LEFT JOIN addresses AS addr \
             ON addr.company_id = channel.company_id \
            AND addr.channel_id = channel.id \
            AND addr.is_primary \
          WHERE channel.company_id = $1 \
            AND channel.department_id = $2 \
            AND channel.kind = 'desk' \
          ORDER BY (channel.id = ANY($3)) DESC, md5($4::uuid::text || channel.id::text), channel.id \
          LIMIT $5",
    )
    .bind(scope.company.as_uuid())
    .bind(dept_id.as_uuid())
    .bind(claimed.iter().map(|signal| signal.channel_id).collect::<Vec<_>>())
    .bind(scope.run.as_uuid())
    .bind(limits::MAX_GATHER_DESKS as i64)
    .fetch_all(&mut **tx)
    .await?;

    let desk_ids: Vec<Uuid> = desk_rows.iter().map(|d| d.id).collect();
    let omitted_desks = desk_rows
        .first()
        .map_or(0, |row| row.total - desk_ids.len() as i64);
    let omitted_steps =
        select_steps_on(tx, scope.company, scope.run, dept_id, &mut signal_steps).await?;

    let mut caps = load_caps_on(
        tx,
        scope.company,
        dept_id,
        dept.parent_id,
        &desk_ids,
        &signal_steps,
    )
    .await?;

    let desks_json: Vec<Value> = desk_rows
        .iter()
        .map(|d| {
            json!({
                "id": d.id.to_string(),
                "slug": d.slug,
                "name": d.name,
                "effective_mode": d.effective_mode,
                "is_public": d.access_mode == "public",
            })
        })
        .collect();

    // Load active learnings for D, desks of D, and active/referenced steps (<= read_ceiling).
    #[derive(sqlx::FromRow)]
    struct LearningRow {
        id: Uuid,
        scope: String,
        department_id: Option<Uuid>,
        channel_id: Option<Uuid>,
        workflow_id: Option<Uuid>,
        step_key: Option<String>,
        kind: String,
        text: String,
        label: Option<String>,
        access_level: i16,
    }

    let (step_workflows, step_keys): (Vec<_>, Vec<_>) = signal_steps.iter().cloned().unzip();
    let learnings_rows: Vec<LearningRow> = sqlx::query_as(
        "SELECT id, scope, department_id, channel_id, workflow_id, step_key, kind, text, label, \
                access_level::smallint AS access_level \
           FROM learnings \
          WHERE company_id = $1 \
            AND state = 'active' \
            AND access_level <= $2::smallint \
            AND ( \
                (scope = 'department' AND department_id = $3) \
                OR (scope = 'desk' AND channel_id = ANY($4)) \
                OR (scope = 'step' AND (workflow_id, step_key) IN ( \
                    SELECT requested.workflow_id, requested.step_key \
                      FROM unnest($5::uuid[], $6::text[]) AS requested(workflow_id, step_key))) \
            ) \
          ORDER BY scope ASC, created_at ASC, id ASC",
    )
    .bind(scope.company.as_uuid())
    .bind(read_ceiling.as_i16())
    .bind(dept_id.as_uuid())
    .bind(&desk_ids)
    .bind(&step_workflows)
    .bind(&step_keys)
    .fetch_all(&mut **tx)
    .await?;

    let mut learnings_json = Vec::with_capacity(learnings_rows.len());
    for l in &learnings_rows {
        let scope_json = match l.scope.as_str() {
            "department" => json!({
                "kind": "department",
                "department_id": l.department_id.unwrap_or_default().to_string(),
            }),
            "desk" => json!({
                "kind": "desk",
                "channel_id": l.channel_id.unwrap_or_default().to_string(),
            }),
            "step" => json!({
                "kind": "step",
                "workflow_id": l.workflow_id.unwrap_or_default().to_string(),
                "step_key": l.step_key.as_deref().unwrap_or(""),
            }),
            _ => continue,
        };
        learnings_json.push(json!({
            "id": l.id.to_string(),
            "scope": scope_json,
            "kind": l.kind,
            "text": l.text,
            "label": l.label,
            "access_level": l.access_level,
        }));
    }

    let workflows: BTreeSet<_> = signal_steps.iter().map(|(workflow, _)| *workflow).collect();
    if !sources
        .is_current_on(
            tx,
            scope.company,
            &workflows.into_iter().collect::<Vec<_>>(),
        )
        .await?
    {
        return Err(LearningStepError::MetadataChanged);
    }
    let steps_json = gather_sources::project(&sources, &signal_steps);
    let limits = facts.compiled().graph().context_limits();
    let mut output = minimal_output(
        "ready",
        dept_id,
        &desk_scope.department_name,
        parent_json,
        &review_deadline_str,
        skipped_above_level,
    );
    output["omitted_scopes"] = json!(omitted_desks + omitted_steps);
    output["signals"] = json!(signals_json);
    output["learnings"] = json!(learnings_json);
    output["desks"] = json!(desks_json);
    output["steps"] = json!(steps_json);
    output["caps"] = std::mem::take(&mut caps);
    let mut floor = gather_input_floor_on(tx, scope.company, scope.run, read_ceiling).await?;
    if max_level.max(floor) == AccessLevel::PUBLIC && read_ceiling > AccessLevel::PUBLIC {
        floor = floor.max(
            analyst_floor_on(
                tx,
                scope.company,
                desk_scope.channel_id,
                &facts,
                &claim.activation.step,
                read_ceiling,
            )
            .await?,
        );
    }
    let projection = super::gather_projection::project_on(
        tx,
        scope.company,
        scope.run,
        dept_id,
        output,
        limits,
        read_ceiling,
        floor,
        max_level,
        &sources,
    )
    .await?;
    let output = projection.output;
    let max_level = projection.level;
    if max_level > AccessLevel::PUBLIC {
        knowledge::raise_content_level_on(tx, scope.company, scope.run, max_level).await?;
    }

    save_receipt_on(
        &mut *tx,
        scope.company,
        scope.run,
        scope.execution,
        GATHER_KIND,
        &output,
        max_level,
    )
    .await?;
    sqlx::query(
        "UPDATE learning_step_receipts SET gather_read_ceiling = $4
          WHERE company_id = $1 AND run_id = $2 AND execution_id = $3",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(read_ceiling.as_i16())
    .execute(&mut **tx)
    .await?;
    ensure_live(&mut *tx, claim, bound).await?;
    Ok(output)
}

fn minimal_output(
    state: &str,
    dept_id: DepartmentId,
    dept_name: &str,
    parent_json: Option<Value>,
    review_deadline: &str,
    skipped_above_level: i64,
) -> Value {
    json!({
        "state": state,
        "department_id": dept_id.as_uuid().to_string(),
        "department_name": dept_name,
        "parent_department": parent_json,
        "review_deadline": review_deadline,
        "signals": [],
        "learnings": [],
        "desks": [],
        "steps": [],
        "fold_skills": [],
        "caps": {
            "department_rules": {"used": 0, "cap": limits::MAX_DEPARTMENT_RULES, "fold_due": false},
            "department_chain": {"used": 0, "cap": limits::MAX_DEPARTMENT_CHAIN_RULES, "fold_due": false},
            "desks": [],
            "steps": []
        },
        "skipped_above_level": skipped_above_level,
        "omitted_scopes": 0,
        "clipped_signal_fields": 0,
    })
}

async fn load_parent_department_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    parent_id: Option<Uuid>,
) -> Result<Option<Value>, LearningStepError> {
    let Some(parent_id) = parent_id else {
        return Ok(None);
    };
    let row: Option<(Uuid, String, String)> = sqlx::query_as(
        "SELECT id, name, slug::text FROM departments WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(parent_id)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.map(|(id, name, slug)| {
        json!({
            "id": id.to_string(),
            "name": name,
            "slug": slug,
        })
    }))
}

#[derive(sqlx::FromRow)]
struct SelectedStep {
    workflow_id: Uuid,
    step_key: String,
    total: i64,
}

pub(super) async fn select_steps_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    run: RunId,
    department: DepartmentId,
    steps: &mut BTreeSet<(Uuid, String)>,
) -> Result<i64, LearningStepError> {
    let (signal_workflows, signal_steps): (Vec<_>, Vec<_>) = steps.iter().cloned().unzip();
    let rows: Vec<SelectedStep> = sqlx::query_as(
        "WITH requested AS MATERIALIZED (
            SELECT workflow_id, step_key FROM unnest($3::uuid[], $4::text[]) AS requested(workflow_id, step_key)
         ), candidates AS (
            SELECT workflow_id, step_key FROM requested
            UNION
            SELECT learning.workflow_id, learning.step_key
              FROM channels AS desk
              JOIN workflow_bindings AS binding ON binding.company_id = desk.company_id
               AND binding.channel_id = desk.id AND binding.active
              JOIN workflow_binding_revisions AS config ON config.company_id = binding.company_id
               AND config.binding_id = binding.id AND config.revision = binding.configuration_revision
              JOIN workflow_versions AS version ON version.company_id = config.company_id AND version.id = config.version_id
              JOIN learnings AS learning ON learning.company_id = version.company_id
               AND learning.workflow_id = version.workflow_id AND learning.scope = 'step' AND learning.state = 'active'
             WHERE desk.company_id = $1 AND desk.department_id = $2 AND desk.kind = 'desk'
         )
         SELECT candidate.workflow_id, candidate.step_key, count(*) OVER () AS total
           FROM candidates AS candidate
           LEFT JOIN requested ON requested.workflow_id = candidate.workflow_id AND requested.step_key = candidate.step_key
          ORDER BY (requested.workflow_id IS NOT NULL) DESC,
                   md5($5::uuid::text || candidate.workflow_id::text || candidate.step_key), candidate.workflow_id, candidate.step_key
          LIMIT $6",
    ).bind(company.as_uuid()).bind(department.as_uuid()).bind(signal_workflows).bind(signal_steps)
        .bind(run.as_uuid()).bind(limits::MAX_GATHER_STEPS as i64).fetch_all(&mut **tx).await?;
    let omitted = rows.first().map_or(0, |row| row.total - rows.len() as i64);
    *steps = rows
        .into_iter()
        .map(|row| (row.workflow_id, row.step_key))
        .collect();
    Ok(omitted)
}

async fn load_caps_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    dept_id: DepartmentId,
    parent_id: Option<Uuid>,
    desk_ids: &[Uuid],
    signal_steps: &BTreeSet<(Uuid, String)>,
) -> Result<Value, LearningStepError> {
    let dept_used: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM learnings \
          WHERE company_id = $1 AND scope = 'department' \
            AND department_id = $2 AND state = 'active'",
    )
    .bind(company.as_uuid())
    .bind(dept_id.as_uuid())
    .fetch_one(&mut **tx)
    .await?;

    let above: i64 = if let Some(pid) = parent_id {
        sqlx::query_scalar(
            "WITH RECURSIVE ancestors(id, parent_id, depth) AS ( \
                 SELECT id, parent_id, 1 FROM departments WHERE company_id = $1 AND id = $2 \
                 UNION ALL \
                 SELECT d.id, d.parent_id, a.depth + 1 \
                   FROM departments AS d JOIN ancestors AS a \
                     ON d.company_id = $1 AND d.id = a.parent_id \
                  WHERE a.depth < $3 \
             ) \
             SELECT COUNT(l.id)::bigint \
               FROM ancestors AS a \
               LEFT JOIN learnings AS l \
                 ON l.company_id = $1 AND l.scope = 'department' \
                AND l.department_id = a.id AND l.state = 'active'",
        )
        .bind(company.as_uuid())
        .bind(pid)
        .bind(MAX_DEPARTMENT_DEPTH as i32)
        .fetch_one(&mut **tx)
        .await?
    } else {
        0
    };

    let heaviest: i64 = sqlx::query_scalar(
        "WITH RECURSIVE \
           dept_counts(department_id, rule_count) AS ( \
               SELECT department_id, COUNT(*)::bigint \
                 FROM learnings \
                WHERE company_id = $1 AND scope = 'department' AND state = 'active' \
                GROUP BY department_id \
           ), \
           paths(id, depth, total_rules) AS ( \
               SELECT d.id, 1, COALESCE(c.rule_count, 0) \
                 FROM departments AS d \
                 LEFT JOIN dept_counts AS c ON c.department_id = d.id \
                WHERE d.company_id = $1 AND d.id = $2 \
               UNION ALL \
               SELECT child.id, p.depth + 1, p.total_rules + COALESCE(c.rule_count, 0) \
                 FROM departments AS child \
                 JOIN paths AS p ON child.company_id = $1 AND child.parent_id = p.id \
                 LEFT JOIN dept_counts AS c ON c.department_id = child.id \
                WHERE p.depth < $3 \
           ) \
         SELECT COALESCE(MAX(total_rules), 0)::bigint FROM paths",
    )
    .bind(company.as_uuid())
    .bind(dept_id.as_uuid())
    .bind(MAX_DEPARTMENT_DEPTH as i32)
    .fetch_one(&mut **tx)
    .await?;

    let dept_rules_due = limits::is_fold_due(
        usize::try_from(dept_used).unwrap_or(0),
        limits::MAX_DEPARTMENT_RULES,
    );
    let chain_used = above + heaviest;
    let dept_chain_due = limits::is_fold_due(
        usize::try_from(chain_used).unwrap_or(0),
        limits::MAX_DEPARTMENT_CHAIN_RULES,
    );

    let desk_counts: Vec<(Uuid, i64)> = sqlx::query_as(
        "SELECT channel_id, COUNT(*)::bigint \
           FROM learnings \
          WHERE company_id = $1 AND scope = 'desk' \
            AND channel_id = ANY($2) AND state = 'active' \
          GROUP BY channel_id",
    )
    .bind(company.as_uuid())
    .bind(desk_ids)
    .fetch_all(&mut **tx)
    .await?;
    let desk_count_map: BTreeMap<Uuid, i64> = desk_counts.into_iter().collect();
    let desks_caps: Vec<Value> = desk_ids
        .iter()
        .map(|cid| {
            let used = desk_count_map.get(cid).copied().unwrap_or(0);
            let due =
                limits::is_fold_due(usize::try_from(used).unwrap_or(0), limits::MAX_DESK_RULES);
            json!({
                "channel_id": cid.to_string(),
                "used": used,
                "cap": limits::MAX_DESK_RULES,
                "fold_due": due,
            })
        })
        .collect();

    #[derive(sqlx::FromRow)]
    struct StepCount {
        workflow_id: Uuid,
        step_key: String,
        rules: i64,
        examples: i64,
    }
    let (workflows, steps): (Vec<_>, Vec<_>) = signal_steps.iter().cloned().unzip();
    let counts: Vec<StepCount> = sqlx::query_as(
        "SELECT requested.workflow_id, requested.step_key,
                count(learning.id) FILTER (WHERE learning.kind = 'rule') AS rules,
                count(learning.id) FILTER (WHERE learning.kind = 'example') AS examples
           FROM unnest($2::uuid[], $3::text[]) AS requested(workflow_id, step_key)
           LEFT JOIN learnings AS learning ON learning.company_id = $1 AND learning.scope = 'step'
             AND learning.workflow_id = requested.workflow_id AND learning.step_key = requested.step_key
             AND learning.state = 'active'
          GROUP BY requested.workflow_id, requested.step_key
          ORDER BY requested.workflow_id, requested.step_key",
    ).bind(company.as_uuid()).bind(workflows).bind(steps).fetch_all(&mut **tx).await?;
    let mut steps_caps = Vec::with_capacity(counts.len());
    for StepCount {
        workflow_id: wf_id,
        step_key,
        rules: rules_used,
        examples: examples_used,
    } in counts
    {
        let due = limits::is_fold_due(
            usize::try_from(rules_used).unwrap_or(0),
            limits::MAX_STEP_RULES,
        ) || limits::is_fold_due(
            usize::try_from(examples_used).unwrap_or(0),
            limits::MAX_STEP_EXAMPLES,
        );
        steps_caps.push(json!({
            "workflow_id": wf_id.to_string(),
            "step_key": step_key,
            "rules_used": rules_used,
            "rules_cap": limits::MAX_STEP_RULES,
            "examples_used": examples_used,
            "examples_cap": limits::MAX_STEP_EXAMPLES,
            "fold_due": due,
        }));
    }

    Ok(json!({
        "department_rules": {
            "used": dept_used,
            "cap": limits::MAX_DEPARTMENT_RULES,
            "fold_due": dept_rules_due
        },
        "department_chain": {
            "used": chain_used,
            "cap": limits::MAX_DEPARTMENT_CHAIN_RULES,
            "fold_due": dept_chain_due
        },
        "desks": desks_caps,
        "steps": steps_caps,
    }))
}

async fn gather_input_floor_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    run: RunId,
    read_ceiling: AccessLevel,
) -> Result<AccessLevel, LearningStepError> {
    let (level, external): (i16, bool) = sqlx::query_as(
        "SELECT content_level::smallint, learning_external_input
           FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    let level = AccessLevel::try_from(level).map_err(|_| LearningStepError::InvalidInput)?;
    Ok(if external {
        level.max(read_ceiling)
    } else {
        level
    })
}

/// Model-only preparation follows the managed analyst step's own practices and
/// step skills in addition to the gathered context. Both contribute to a fold's floor.
async fn analyst_floor_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    desk: Uuid,
    bundle: &PublishedBundle,
    gather_step: &StepId,
    ceiling: AccessLevel,
) -> Result<AccessLevel, LearningStepError> {
    use crate::adapters::persistence::{
        learning::{PracticeStep, load_practices_on},
        skill::layer_skills::{SkillStep, load_prepared_skills_on},
    };

    let compiled = bundle.compiled();
    let definition = compiled.graph().definition();
    let mut floor = AccessLevel::PUBLIC;
    let labels = extract_model_step_labels_from_str(compiled.source());
    for (step, definition_step) in &definition.steps {
        let Some(kind @ (ModelStep::Classify | ModelStep::Decide)) =
            ModelStep::of(definition_step.step_type.as_str())
        else {
            continue;
        };
        if !input_dependencies(bundle, step)?.contains(gather_step) {
            continue;
        }
        let practices = load_practices_on(
            tx,
            company,
            PracticeStep {
                kind,
                channel_id: Some(desk),
                workflow_id: definition.workflow_id,
                step_key: step.as_str(),
                allowed_labels: labels.get(step.as_str()).map(|step| &step.labels),
            },
            ceiling,
        )
        .await?;
        let skills = load_prepared_skills_on(
            tx,
            company,
            SkillStep {
                kind,
                channel_id: Some(desk),
                workflow_id: definition.workflow_id,
                key: step.as_str(),
            },
            &[],
            ceiling,
        )
        .await?;
        floor = floor
            .max(practices.max_access_level().unwrap_or(AccessLevel::PUBLIC))
            .max(skills.max_access_level().unwrap_or(AccessLevel::PUBLIC));
    }
    Ok(floor)
}
