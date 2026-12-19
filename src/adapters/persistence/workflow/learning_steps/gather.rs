//! `learning.gather` transactional handler (`plan/.archive/feedback-learning/03` Batch A).
use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{
    ensure_live, extract_step_metadata, frozen_inputs_on, load_receipt_on, lock_fenced_facts,
    resolve_run_desk_on, save_receipt_on,
};
use crate::adapters::persistence::workflow::{
    knowledge, learning_signals, memory_steps, persistence_bound::WriteBound,
};
use crate::app_error::AppResult;
use crate::application::learning::limits;
use crate::application::workflow::{
    learning_steps::{GATHER_KIND, LearningStepError},
    lease::ClaimedWorkflow,
    polling::WorkflowStepKind,
};
use crate::domain::{
    entities::{
        access_level::AccessLevel,
        department::{DepartmentId, MAX_DEPARTMENT_DEPTH},
    },
    workflow::CompanyId,
};

pub(super) async fn gather_on(
    tx: &mut Transaction<'_, Postgres>,
    claim: &ClaimedWorkflow,
    bound: &WriteBound,
) -> Result<Value, LearningStepError> {
    let scope = claim.fence.scope;
    // Bulk reads come before the company fence (persistence AGENTS.md): run counts grow with
    // traffic, and every lease claim in the company waits while the fence is held.
    let prefetched = prefetch_effectiveness_on(tx, scope.company, scope.run).await?;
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
        learning_signals_dropped: i64,
        parent_id: Option<Uuid>,
    }
    let Some(dept) = sqlx::query_as::<_, DeptLock>(
        "SELECT (archived_at IS NOT NULL) AS archived, \
                learning_pass_run_id, \
                learning_signals_dropped, \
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

    // 2. Return deferred signals still claimed by a finished (or deleted) pass.
    let deferred: Vec<(Uuid, i16, bool)> = sqlx::query_as(
        "SELECT signal.id, signal.deferrals, EXISTS ( \
                SELECT 1 FROM learning_step_receipts AS receipt \
                 WHERE receipt.company_id = signal.company_id AND receipt.run_id = signal.pass_run_id \
                   AND receipt.step_kind = 'learning.apply' \
                   AND receipt.output->'refused_signal_ids' ? signal.id::text) AS refused \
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
    for (sig_id, current_deferrals, refused) in deferred {
        let next_deferrals = if refused {
            0
        } else {
            current_deferrals.saturating_add(1)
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

    let snapshot_dropped = dept
        .learning_signals_dropped
        .saturating_add(deferral_dropped);
    sqlx::query(
        "UPDATE departments \
            SET learning_last_skipped_above_level = $3, \
                learning_last_signals_dropped = $4, \
                learning_signals_dropped = 0 \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(scope.company.as_uuid())
    .bind(dept_id.as_uuid())
    .bind(i32::try_from(skipped_above_level).unwrap_or(i32::MAX))
    .bind(snapshot_dropped)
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
    let mut claimed_signal_ids: Vec<Uuid> = Vec::with_capacity(claimed.len());
    let mut signals_json = Vec::with_capacity(claimed.len());
    for row in &claimed {
        claimed_signal_ids.push(row.id);
        let level =
            AccessLevel::try_from(row.access_level).map_err(|_| LearningStepError::InvalidInput)?;
        if level > max_level {
            max_level = level;
        }
        if let (Some(wf_id), Some(step_key)) = (row.workflow_id, row.step_key.as_deref()) {
            signal_steps.insert((wf_id, step_key.to_owned()));
        }
        let truncated_text =
            learning_signals::truncate_utf8_bytes(&row.text, limits::MAX_GATHER_SIGNAL_TEXT_BYTES);
        signals_json.push(json!({
            "id": row.id.to_string(),
            "kind": row.kind,
            "text": truncated_text,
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
    }
    let desk_rows: Vec<DeskRow> = sqlx::query_as(
        "SELECT channel.id, \
                COALESCE(addr.slug::text, channel.id::text) AS slug, \
                channel.name, \
                public.learning_mode_effective(channel.company_id, channel.id) AS effective_mode, \
                channel.access_mode \
           FROM channels AS channel \
           LEFT JOIN addresses AS addr \
             ON addr.company_id = channel.company_id \
            AND addr.channel_id = channel.id \
            AND addr.is_primary \
          WHERE channel.company_id = $1 \
            AND channel.department_id = $2 \
            AND channel.kind = 'desk' \
          ORDER BY lower(channel.name) ASC, channel.id ASC",
    )
    .bind(scope.company.as_uuid())
    .bind(dept_id.as_uuid())
    .fetch_all(&mut **tx)
    .await?;

    let desk_ids: Vec<Uuid> = desk_rows.iter().map(|d| d.id).collect();
    if !desk_ids.is_empty() {
        let bound_steps: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT DISTINCT l.workflow_id, l.step_key \
               FROM learnings AS l \
               JOIN workflow_bindings AS b \
                 ON b.company_id = l.company_id \
                AND b.active = true \
                AND b.channel_id = ANY($2) \
               JOIN workflow_binding_revisions AS brev \
                 ON brev.company_id = b.company_id \
                AND brev.binding_id = b.id \
                AND brev.revision = b.configuration_revision \
               JOIN workflow_versions AS wv \
                 ON wv.company_id = brev.company_id \
                AND wv.id = brev.version_id \
                AND wv.workflow_id = l.workflow_id \
              WHERE l.company_id = $1 \
                AND l.scope = 'step' \
                AND l.state = 'active' \
                AND l.workflow_id IS NOT NULL \
                AND l.step_key IS NOT NULL",
        )
        .bind(scope.company.as_uuid())
        .bind(&desk_ids)
        .fetch_all(&mut **tx)
        .await?;
        for (wf_id, step_key) in bound_steps {
            signal_steps.insert((wf_id, step_key));
        }
    }

    let caps_info = load_caps_on(
        tx,
        scope.company,
        dept_id,
        dept.parent_id,
        &desk_ids,
        &signal_steps,
    )
    .await?;

    // Empty pass ONLY when zero signals were claimed AND no scope in D is `fold_due` (`05` B1).
    if claimed.is_empty() && !caps_info.any_fold_due {
        let output = minimal_output(
            "empty",
            dept_id,
            &desk_scope.department_name,
            parent_json,
            &review_deadline_str,
            skipped_above_level,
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
        older_than_90d: bool,
    }

    let mut learnings_rows: Vec<LearningRow> = sqlx::query_as(
        "SELECT id, scope, department_id, channel_id, workflow_id, step_key, kind, text, label, \
                access_level::smallint AS access_level, \
                (created_at < clock_timestamp() - make_interval(days => $5)) AS older_than_90d \
           FROM learnings \
          WHERE company_id = $1 \
            AND state = 'active' \
            AND access_level <= $2::smallint \
            AND ( \
                (scope = 'department' AND department_id = $3) \
                OR (scope = 'desk' AND channel_id = ANY($4)) \
            ) \
          ORDER BY scope ASC, created_at ASC, id ASC",
    )
    .bind(scope.company.as_uuid())
    .bind(read_ceiling.as_i16())
    .bind(dept_id.as_uuid())
    .bind(&desk_ids)
    .bind(i32::try_from(limits::IDLE_LEARNING_DAYS).unwrap_or(90))
    .fetch_all(&mut **tx)
    .await?;

    for (wf_id, step_key) in &signal_steps {
        let mut step_learnings: Vec<LearningRow> = sqlx::query_as(
            "SELECT id, scope, department_id, channel_id, workflow_id, step_key, kind, text, label, \
                    access_level::smallint AS access_level, \
                    (created_at < clock_timestamp() - make_interval(days => $5)) AS older_than_90d \
               FROM learnings \
              WHERE company_id = $1 \
                AND state = 'active' \
                AND scope = 'step' \
                AND workflow_id = $2 \
                AND step_key = $3 \
                AND access_level <= $4::smallint \
              ORDER BY created_at ASC, id ASC",
        )
        .bind(scope.company.as_uuid())
        .bind(wf_id)
        .bind(step_key)
        .bind(read_ceiling.as_i16())
        .bind(i32::try_from(limits::IDLE_LEARNING_DAYS).unwrap_or(90))
        .fetch_all(&mut **tx)
        .await?;
        learnings_rows.append(&mut step_learnings);
    }

    // Batch-compute effectiveness metrics (`runs_with` 30d, `signals_after`, `idle` > 90d & 0 runs)
    // directly from `run_practices`, `learning_signals`, and `workflow_runs` (`05` Batch C #1–2).
    let learning_ids: Vec<Uuid> = learnings_rows.iter().map(|l| l.id).collect();
    // Only learnings created between the prefetch and the fence are read under it.
    let late: Vec<Uuid> = learning_ids
        .iter()
        .copied()
        .filter(|id| !prefetched.covered.contains(id))
        .collect();
    let mut effectiveness = prefetched;
    effectiveness.absorb(effectiveness_on(tx, scope.company, &late).await?);
    let runs_with_map = &effectiveness.runs_with;

    let signals_after_map: BTreeMap<Uuid, i64> =
        if learning_ids.is_empty() || claimed_signal_ids.is_empty() {
            BTreeMap::new()
        } else {
            sqlx::query_as::<_, (Uuid, i64)>(
                "SELECT rp.learning_id, COUNT(DISTINCT sig.id)::bigint \
                   FROM learning_signals AS sig \
                   JOIN run_practices AS rp \
                     ON rp.company_id = sig.company_id \
                    AND rp.run_id = sig.run_id \
                  WHERE sig.company_id = $1 \
                    AND sig.id = ANY($2) \
                    AND rp.learning_id = ANY($3) \
                  GROUP BY rp.learning_id",
            )
            .bind(scope.company.as_uuid())
            .bind(&claimed_signal_ids)
            .bind(&learning_ids)
            .fetch_all(&mut **tx)
            .await?
            .into_iter()
            .collect()
        };

    let scopes_with_runs = &effectiveness.scopes_with_runs;

    let mut learnings_json = Vec::with_capacity(learnings_rows.len());
    for l in &learnings_rows {
        let level =
            AccessLevel::try_from(l.access_level).map_err(|_| LearningStepError::InvalidInput)?;
        if level > max_level {
            max_level = level;
        }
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
        let runs_with = runs_with_map.get(&l.id).copied().unwrap_or(0);
        let signals_after = signals_after_map.get(&l.id).copied().unwrap_or(0);
        let idle = is_idle(l.older_than_90d, scopes_with_runs.contains(&l.id));
        learnings_json.push(json!({
            "id": l.id.to_string(),
            "scope": scope_json,
            "kind": l.kind,
            "text": l.text,
            "label": l.label,
            "access_level": l.access_level,
            "runs_with": runs_with,
            "signals_after": signals_after,
            "idle": idle,
        }));
    }

    // Load step kinds & valid labels for referenced steps from latest published version (or draft).
    let mut workflow_sources: BTreeMap<Uuid, String> = BTreeMap::new();
    let mut steps_json = Vec::new();
    for (wf_id, step_key) in &signal_steps {
        let source = match workflow_sources.get(wf_id) {
            Some(s) => s.clone(),
            None => {
                let latest: Option<String> = sqlx::query_scalar(
                    "SELECT source FROM workflow_versions \
                      WHERE company_id = $1 AND workflow_id = $2 \
                      ORDER BY draft_revision DESC, created_at DESC, id DESC LIMIT 1",
                )
                .bind(scope.company.as_uuid())
                .bind(wf_id)
                .fetch_optional(&mut **tx)
                .await?;
                let resolved = match latest {
                    Some(s) => s,
                    None => sqlx::query_scalar::<_, String>(
                        "SELECT source FROM workflow_definitions \
                          WHERE company_id = $1 AND id = $2",
                    )
                    .bind(scope.company.as_uuid())
                    .bind(wf_id)
                    .fetch_optional(&mut **tx)
                    .await?
                    .unwrap_or_default(),
                };
                workflow_sources.insert(*wf_id, resolved.clone());
                resolved
            }
        };
        if let Some((step_type, labels)) = extract_step_metadata(&source, step_key) {
            steps_json.push(json!({
                "workflow_id": wf_id.to_string(),
                "step_key": step_key,
                "step_type": step_type,
                "labels": labels,
            }));
        }
    }

    let (fold_skills_json, skill_level) =
        load_fold_skills_on(tx, scope.company, dept_id, &caps_info, read_ceiling).await?;
    max_level = max_level.max(skill_level);

    // 5. Raise the run's content level to the highest claimed signal / loaded learning level.
    if max_level > AccessLevel::PUBLIC {
        knowledge::raise_content_level_on(tx, scope.company, scope.run, max_level).await?;
    }

    let output = json!({
        "state": "ready",
        "department_id": dept_id.as_uuid().to_string(),
        "department_name": desk_scope.department_name,
        "parent_department": parent_json,
        "review_deadline": review_deadline_str,
        "signals": signals_json,
        "learnings": learnings_json,
        "desks": desks_json,
        "steps": steps_json,
        "fold_skills": fold_skills_json,
        "caps": caps_info.caps_json,
        "skipped_above_level": skipped_above_level,
    });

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

struct CapsInfo {
    caps_json: Value,
    any_fold_due: bool,
    dept_fold_due: bool,
    fold_due_desks: Vec<Uuid>,
    fold_due_steps: Vec<(Uuid, String)>,
}

async fn load_caps_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    dept_id: DepartmentId,
    parent_id: Option<Uuid>,
    desk_ids: &[Uuid],
    signal_steps: &BTreeSet<(Uuid, String)>,
) -> Result<CapsInfo, LearningStepError> {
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
    let dept_fold_due = dept_rules_due || dept_chain_due;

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
    let mut fold_due_desks = Vec::new();
    let desks_caps: Vec<Value> = desk_ids
        .iter()
        .map(|cid| {
            let used = desk_count_map.get(cid).copied().unwrap_or(0);
            let due =
                limits::is_fold_due(usize::try_from(used).unwrap_or(0), limits::MAX_DESK_RULES);
            if due {
                fold_due_desks.push(*cid);
            }
            json!({
                "channel_id": cid.to_string(),
                "used": used,
                "cap": limits::MAX_DESK_RULES,
                "fold_due": due,
            })
        })
        .collect();

    let mut fold_due_steps = Vec::new();
    let mut steps_caps = Vec::with_capacity(signal_steps.len());
    for (wf_id, step_key) in signal_steps {
        let (rules_used, examples_used): (i64, i64) = sqlx::query_as(
            "SELECT COUNT(*) FILTER (WHERE kind = 'rule')::bigint, \
                    COUNT(*) FILTER (WHERE kind = 'example')::bigint \
               FROM learnings \
              WHERE company_id = $1 AND scope = 'step' \
                AND workflow_id = $2 AND step_key = $3 AND state = 'active'",
        )
        .bind(company.as_uuid())
        .bind(wf_id)
        .bind(step_key)
        .fetch_one(&mut **tx)
        .await?;
        let due = limits::is_fold_due(
            usize::try_from(rules_used).unwrap_or(0),
            limits::MAX_STEP_RULES,
        ) || limits::is_fold_due(
            usize::try_from(examples_used).unwrap_or(0),
            limits::MAX_STEP_EXAMPLES,
        );
        if due {
            fold_due_steps.push((*wf_id, step_key.clone()));
        }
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

    let any_fold_due = dept_fold_due || !fold_due_desks.is_empty() || !fold_due_steps.is_empty();
    let caps_json = json!({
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
    });

    Ok(CapsInfo {
        caps_json,
        any_fold_due,
        dept_fold_due,
        fold_due_desks,
        fold_due_steps,
    })
}

/// Loads attached layer skills for `fold_due` scopes (`05` Batch B #1, `FBL-P05-G1-N2`).
/// Includes only reachable skills owned by department D (or within D's subtree via `unit_reaches`)
/// so the analyst never targets an uneditable ancestor/root skill.
async fn load_fold_skills_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    dept_id: DepartmentId,
    caps: &CapsInfo,
    read_ceiling: AccessLevel,
) -> Result<(Vec<Value>, AccessLevel), LearningStepError> {
    if !caps.any_fold_due {
        return Ok((Vec::new(), AccessLevel::PUBLIC));
    }
    #[derive(sqlx::FromRow)]
    struct SkillRow {
        skill_id: Uuid,
        slug: String,
        name: String,
        description: String,
        revision_id: Uuid,
        revision_number: i32,
        instructions: String,
        access_level: i16,
    }
    let mut out = Vec::new();
    let mut max_level = AccessLevel::PUBLIC;
    let mut push_rows = |out: &mut Vec<Value>,
                         scope_json: Value,
                         rows: Vec<SkillRow>|
     -> Result<(), LearningStepError> {
        for r in rows {
            if out.len() >= 128 {
                break;
            }
            let level = AccessLevel::try_from(r.access_level)
                .map_err(|_| LearningStepError::InvalidInput)?;
            max_level = max_level.max(level);
            out.push(json!({
                "scope": scope_json,
                "skill_id": r.skill_id.to_string(),
                "slug": r.slug,
                "name": r.name,
                "description": r.description,
                "revision_id": r.revision_id.to_string(),
                "revision_number": r.revision_number,
                "instructions": r.instructions,
            }));
        }
        Ok(())
    };

    if caps.dept_fold_due {
        let rows: Vec<SkillRow> = sqlx::query_as(
            "SELECT s.id AS skill_id, s.slug::text AS slug, rev.name, rev.description, \
                    rev.id AS revision_id, rev.number AS revision_number, rev.instructions, rev.access_level::smallint AS access_level \
               FROM layer_skills AS ls \
               JOIN skills AS s ON s.company_id = ls.company_id AND s.id = ls.skill_id \
               JOIN skill_revisions AS rev ON rev.id = s.current_revision_id \
              WHERE ls.company_id = $1 AND ls.layer = 'department' AND ls.department_id = $2 \
                AND cardinality(rev.required_tools) = 0 \
                AND public.unit_reaches($1, $2, s.unit_id) \
                AND s.unit_id = $2 AND rev.access_level <= $3::smallint \
              ORDER BY ls.position ASC, ls.id ASC",
        )
        .bind(company.as_uuid())
        .bind(dept_id.as_uuid())
        .bind(read_ceiling.as_i16())
        .fetch_all(&mut **tx)
        .await?;
        push_rows(
            &mut out,
            json!({"kind": "department", "department_id": dept_id.as_uuid().to_string()}),
            rows,
        )?;
    }

    for &desk_id in &caps.fold_due_desks {
        let rows: Vec<SkillRow> = sqlx::query_as(
            "SELECT s.id AS skill_id, s.slug::text AS slug, rev.name, rev.description, \
                    rev.id AS revision_id, rev.number AS revision_number, rev.instructions, rev.access_level::smallint AS access_level \
               FROM layer_skills AS ls \
               JOIN skills AS s ON s.company_id = ls.company_id AND s.id = ls.skill_id \
               JOIN skill_revisions AS rev ON rev.id = s.current_revision_id \
              WHERE ls.company_id = $1 AND ls.layer = 'desk' AND ls.channel_id = $2 \
                AND cardinality(rev.required_tools) = 0 \
                AND public.unit_reaches($1, $3, s.unit_id) \
                AND s.unit_id = $3 AND rev.access_level <= $4::smallint \
              ORDER BY ls.position ASC, ls.id ASC",
        )
        .bind(company.as_uuid())
        .bind(desk_id)
        .bind(dept_id.as_uuid())
        .bind(read_ceiling.as_i16())
        .fetch_all(&mut **tx)
        .await?;
        push_rows(
            &mut out,
            json!({"kind": "desk", "channel_id": desk_id.to_string()}),
            rows,
        )?;
    }

    for (wf_id, step_key) in &caps.fold_due_steps {
        let rows: Vec<SkillRow> = sqlx::query_as(
            "SELECT s.id AS skill_id, s.slug::text AS slug, rev.name, rev.description, \
                    rev.id AS revision_id, rev.number AS revision_number, rev.instructions, rev.access_level::smallint AS access_level \
               FROM layer_skills AS ls \
               JOIN skills AS s ON s.company_id = ls.company_id AND s.id = ls.skill_id \
               JOIN skill_revisions AS rev ON rev.id = s.current_revision_id \
              WHERE ls.company_id = $1 AND ls.layer = 'step' \
                AND ls.workflow_id = $2 AND ls.step_key = $3 \
                AND cardinality(rev.required_tools) = 0 \
                AND public.unit_reaches($1, $4, s.unit_id) \
                AND s.unit_id = $4 AND rev.access_level <= $5::smallint \
              ORDER BY ls.position ASC, ls.id ASC",
        )
        .bind(company.as_uuid())
        .bind(wf_id)
        .bind(step_key)
        .bind(dept_id.as_uuid())
        .bind(read_ceiling.as_i16())
        .fetch_all(&mut **tx)
        .await?;
        push_rows(
            &mut out,
            json!({"kind": "step", "workflow_id": wf_id.to_string(), "step_key": step_key}),
            rows,
        )?;
    }

    Ok((out, max_level))
}

/// Effectiveness facts (`05` Batch C #1–2) for the learnings in `covered`: runs that rendered each
/// in the window, and whether its scope had any run.
#[derive(Default)]
struct Effectiveness {
    covered: BTreeSet<Uuid>,
    runs_with: BTreeMap<Uuid, i64>,
    scopes_with_runs: BTreeSet<Uuid>,
}

impl Effectiveness {
    fn absorb(&mut self, other: Effectiveness) {
        self.covered.extend(other.covered);
        self.runs_with.extend(other.runs_with);
        self.scopes_with_runs.extend(other.scopes_with_runs);
    }
}

async fn effectiveness_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    ids: &[Uuid],
) -> Result<Effectiveness, LearningStepError> {
    if ids.is_empty() {
        return Ok(Effectiveness::default());
    }
    let runs_with = sqlx::query_as::<_, (Uuid, i64)>(
        "SELECT learning_id, COUNT(DISTINCT run_id)::bigint \
           FROM run_practices \
          WHERE company_id = $1 \
            AND learning_id = ANY($2) \
            AND created_at >= clock_timestamp() - make_interval(days => $3) \
          GROUP BY learning_id",
    )
    .bind(company.as_uuid())
    .bind(ids)
    .bind(i32::try_from(limits::EFFECTIVENESS_WINDOW_DAYS).unwrap_or(30))
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .collect();
    let scopes_with_runs = learnings_with_scope_runs_on(tx, company, ids).await?;
    Ok(Effectiveness {
        covered: ids.iter().copied().collect(),
        runs_with,
        scopes_with_runs,
    })
}

/// Reads, before the company fence, the effectiveness of every active learning the pass could
/// report: a superset of what gather selects under the fence (any level; step learnings of any
/// pending signal's step or of a workflow bound on one of the department's desks). A run without a
/// desk prefetches nothing and fails under the fence as before.
async fn prefetch_effectiveness_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    run: crate::domain::workflow::RunId,
) -> Result<Effectiveness, LearningStepError> {
    let department = match resolve_run_desk_on(&mut *tx, company, run).await {
        Ok(desk) => desk.department_id,
        Err(LearningStepError::Storage(error)) => return Err(LearningStepError::Storage(error)),
        Err(_) => return Ok(Effectiveness::default()),
    };
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT learning.id \
           FROM learnings AS learning \
          WHERE learning.company_id = $1 \
            AND learning.state = 'active' \
            AND CASE learning.scope \
                  WHEN 'department' THEN learning.department_id = $2 \
                  WHEN 'desk' THEN EXISTS ( \
                      SELECT 1 FROM channels AS channel \
                       WHERE channel.company_id = learning.company_id \
                         AND channel.id = learning.channel_id \
                         AND channel.department_id = $2 \
                         AND channel.kind = 'desk') \
                  WHEN 'step' THEN EXISTS ( \
                      SELECT 1 FROM learning_signals AS signal \
                       WHERE signal.company_id = learning.company_id \
                         AND signal.department_id = $2 \
                         AND signal.state = 'pending' \
                         AND signal.workflow_id = learning.workflow_id \
                         AND signal.step_key = learning.step_key) \
                    OR EXISTS ( \
                      SELECT 1 FROM workflow_bindings AS binding \
                        JOIN channels AS channel \
                          ON channel.company_id = binding.company_id \
                         AND channel.id = binding.channel_id \
                         AND channel.department_id = $2 \
                         AND channel.kind = 'desk' \
                        JOIN workflow_binding_revisions AS brev \
                          ON brev.company_id = binding.company_id \
                         AND brev.binding_id = binding.id \
                         AND brev.revision = binding.configuration_revision \
                        JOIN workflow_versions AS version \
                          ON version.company_id = brev.company_id \
                         AND version.id = brev.version_id \
                       WHERE binding.company_id = learning.company_id \
                         AND binding.active \
                         AND version.workflow_id = learning.workflow_id) \
                  ELSE false \
                END",
    )
    .bind(company.as_uuid())
    .bind(department.as_uuid())
    .fetch_all(&mut **tx)
    .await?;
    effectiveness_on(tx, company, &ids).await
}

/// The learnings whose effectiveness gather would read before the fence for `run`'s pass.
#[cfg(test)]
pub(crate) async fn prefetched_learning_ids(
    pool: &sqlx::PgPool,
    company: CompanyId,
    run: crate::domain::workflow::RunId,
) -> BTreeSet<Uuid> {
    let mut tx = pool.begin().await.unwrap();
    let covered = prefetch_effectiveness_on(&mut tx, company, run)
        .await
        .unwrap_or_else(|_| panic!("prefetch failed"))
        .covered;
    tx.rollback().await.unwrap();
    covered
}

/// `idle` (`05` Batch C #2): older than `IDLE_LEARNING_DAYS` and its scope had no runs. Gather
/// and the review view both decide it here so the reviewer sees what the analyst was told.
pub(super) fn is_idle(older_than_idle_days: bool, scope_had_runs: bool) -> bool {
    older_than_idle_days && !scope_had_runs
}

/// The learnings among `ids` whose scope had any non-pass run: a department's desks, the desk, or
/// an execution of the step.
pub(super) async fn learnings_with_scope_runs_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    ids: &[Uuid],
) -> AppResult<BTreeSet<Uuid>> {
    if ids.is_empty() {
        return Ok(BTreeSet::new());
    }
    let rows: Vec<Uuid> = sqlx::query_scalar(
        "SELECT learning.id FROM learnings AS learning \
          WHERE learning.company_id = $1 AND learning.id = ANY($2) \
            AND CASE learning.scope \
                  WHEN 'department' THEN EXISTS ( \
                      SELECT 1 FROM workflow_runs AS run \
                        JOIN channels AS channel \
                          ON channel.company_id = run.company_id AND channel.id = run.channel_id \
                       WHERE run.company_id = learning.company_id \
                         AND channel.department_id = learning.department_id \
                         AND NOT run.is_learning_pass) \
                  WHEN 'desk' THEN EXISTS ( \
                      SELECT 1 FROM workflow_runs AS run \
                       WHERE run.company_id = learning.company_id \
                         AND run.channel_id = learning.channel_id \
                         AND NOT run.is_learning_pass) \
                  WHEN 'step' THEN EXISTS ( \
                      SELECT 1 FROM workflow_executions AS execution \
                        JOIN workflow_runs AS run \
                          ON run.company_id = execution.company_id AND run.id = execution.run_id \
                       WHERE execution.company_id = learning.company_id \
                         AND run.workflow_id = learning.workflow_id \
                         AND execution.step_id = learning.step_key \
                         AND NOT run.is_learning_pass) \
                  ELSE false \
                END",
    )
    .bind(company.as_uuid())
    .bind(ids)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().collect())
}
