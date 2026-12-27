//! `learning.apply` transactional handler (`plan/.archive/feedback-learning/03` Batch A).
//!
//! Enforces the global lock-order DAG (`FBL-P03-B1-G1 / rev 2`):
//! 1. Optional `pg_advisory_xact_lock('learning_signals:' || company || ':' || parent_id)` when any
//!    change has `op == "move_up"`, BEFORE locking `departments`.
//! 2. `departments` (`ORDER BY id ASC FOR UPDATE`) — D's full chain + sibling departments owning
//!    desks with active bindings of any referenced step-scoped workflow.
//! 3. `channels` (`ORDER BY id ASC FOR UPDATE`) — D's desks + all desks with active bindings of
//!    referenced step-scoped workflows.
//! 4. `workflow_definitions` (`ORDER BY id ASC FOR UPDATE`) — referenced step-scoped workflows.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{
    PassSeat, ensure_live, frozen_inputs_on, load_receipt_on, lock_fenced_facts,
    resolve_run_desk_on, save_receipt_on,
};
use crate::adapters::persistence::learning::{
    LearningWriter,
    fold::{ReviewedFold, apply_fold_on},
};
use crate::adapters::persistence::workflow::{
    authority, decisions::sandbox_reviewer_on, knowledge, memory_steps,
    persistence_bound::WriteBound, sandbox_run, source_metadata::WorkflowSources,
};
use crate::application::learning::{
    CAP_REACHED_CODE, CHAIN_CAP_REACHED_CODE, FOLD_NEEDED_REASON, LEARNING_CHANGED_CODE, limits,
    normalize_label, normalize_practice_text, normalize_step_key,
};
use crate::application::ports::administration::ManagementTarget;
use crate::application::workflow::{
    WorkflowActor,
    learning_steps::{
        APPLY_KIND, LearningStepError, canonical_change_digest, canonical_fold_digest,
    },
    lease::{ClaimedWorkflow, WorkflowFence},
    polling::WorkflowStepKind,
};
use crate::domain::{
    entities::{
        access_level::AccessLevel,
        department::{DepartmentId, MAX_DEPARTMENT_DEPTH},
        learning::{
            FoldTarget, LearningId, LearningKind, LearningMode, LearningRetireReason,
            LearningScope, LearningSignalAuthor,
        },
        skill::{LayerSkillTarget, MAX_LAYER_SKILLS_PER_TARGET},
        value_objects::SkillSlug,
    },
    workflow::{CompanyId, RunId, WorkflowId},
};
use sqlx::Acquire;

struct ApprovedContext {
    decision_id: Uuid,
    writer: LearningWriter,
    dismissals: BTreeSet<Uuid>,
    approved_digests: BTreeMap<String, usize>,
    approved_fold_digests: BTreeMap<String, usize>,
    proposed_fold_levels: BTreeMap<String, AccessLevel>,
}

#[derive(Clone)]
struct ClaimedSignal {
    access_level: AccessLevel,
}

pub(super) async fn apply_on(
    tx: &mut Transaction<'_, Postgres>,
    claim: &ClaimedWorkflow,
    bound: &WriteBound,
) -> Result<Value, LearningStepError> {
    let scope = claim.fence.scope;
    let sources = prefetch_sources_on(tx, claim.fence).await?;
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

    let inputs = frozen_inputs_on(tx, &facts, claim, &WorkflowStepKind(APPLY_KIND.into())).await?;
    let changes = inputs
        .get("changes")
        .and_then(Value::as_array)
        .ok_or(LearningStepError::InvalidInput)?
        .clone();
    let folds = inputs
        .get("folds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if folds.len() > limits::MAX_FOLDS_PER_PASS {
        return Err(LearningStepError::InvalidInput);
    }
    let proposed_dismissals: BTreeSet<Uuid> = inputs
        .get("handled")
        .and_then(Value::as_array)
        .ok_or(LearningStepError::InvalidInput)?
        .iter()
        .map(|v| {
            v.as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or(LearningStepError::InvalidInput)
        })
        .collect::<Result<_, _>>()?;
    let approval_step = inputs
        .get("approval_step")
        .and_then(Value::as_str)
        .map(str::to_owned);

    let dept_id = desk_scope.department_id;

    // Reviewed mode: read the immutable submitted decision from the database before acquiring scope locks.
    let mut approved = if let Some(ref step_name) = approval_step {
        Some(load_approved_decision_on(tx, scope.company, scope.run, step_name).await?)
    } else {
        None
    };

    // Revalidate the prefetched draft and version identities after locking the company fence.
    let referenced_workflows = collect_referenced_workflows(&changes, &folds);
    let workflows: Vec<_> = referenced_workflows
        .iter()
        .map(|workflow| workflow.as_uuid())
        .collect();
    if !sources.is_current_on(tx, scope.company, &workflows).await? {
        return Err(LearningStepError::MetadataChanged);
    }
    // Acquire scope locks in strict global order, retrying once via SAVEPOINT if a concurrent
    // reparent or new active workflow binding changed the lock set before locks were held.
    let has_move_up = changes
        .iter()
        .any(|c| c.get("op").and_then(Value::as_str) == Some("move_up"));

    let locked = acquire_scope_locks_on(
        tx,
        scope.company,
        dept_id,
        &referenced_workflows,
        has_move_up,
    )
    .await?;

    let read_ceiling = memory_steps::read_ceiling_for(tx, claim.fence).await?;

    // Load all claimed signals belonging to this run.
    let claimed_rows: Vec<(Uuid, i16)> = sqlx::query_as(
        "SELECT id, access_level::smallint \
           FROM learning_signals \
          WHERE company_id = $1 AND pass_run_id = $2 AND state = 'claimed' AND department_id = $3",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(dept_id.as_uuid())
    .fetch_all(&mut **tx)
    .await?;
    let run_id = scope.run.as_uuid();
    let (input_level, run_external, pass_external, pass_exact): (i16, bool, bool, bool) =
        sqlx::query_as(
            "SELECT run.content_level::smallint, run.learning_external_input, \
                run.learning_external_input OR EXISTS (SELECT 1 FROM learning_signals AS signal \
                    WHERE signal.company_id = run.company_id AND signal.pass_run_id = run.id \
                      AND signal.department_id = $3 AND signal.external), \
                run.content_exact AND NOT EXISTS (SELECT 1 FROM learning_signals AS signal \
                    WHERE signal.company_id = run.company_id AND signal.pass_run_id = run.id \
                      AND signal.department_id = $3 AND NOT signal.content_exact) \
           FROM workflow_runs AS run WHERE run.company_id = $1 AND run.id = $2",
        )
        .bind(scope.company.as_uuid())
        .bind(run_id)
        .bind(dept_id.as_uuid())
        .fetch_one(&mut **tx)
        .await?;
    let input_level =
        AccessLevel::try_from(input_level).map_err(|_| LearningStepError::InvalidInput)?;
    let fold_input_level = if run_external {
        read_ceiling.max(input_level)
    } else {
        input_level
    };
    let mut claimed_signals: BTreeMap<Uuid, ClaimedSignal> = BTreeMap::new();
    for (id, raw_lvl) in claimed_rows {
        let access_level =
            AccessLevel::try_from(raw_lvl).map_err(|_| LearningStepError::InvalidInput)?;
        claimed_signals.insert(id, ClaimedSignal { access_level });
    }

    let cited: BTreeSet<Uuid> = changes
        .iter()
        .filter_map(|change| change.get("sources").and_then(Value::as_array))
        .flatten()
        .filter_map(|source| source.as_str().and_then(|id| Uuid::parse_str(id).ok()))
        .filter(|id| claimed_signals.contains_key(id))
        .collect();
    let writer = if let Some(approval) = &approved {
        approval.writer.clone()
    } else {
        match desk_scope.seat {
            PassSeat::Person(actor) => {
                let level = match authority::authorize_person_read_on(tx, scope.company, actor).await {
                    Ok(level) => Some(level),
                    Err(crate::app_error::AppError::NotFound(_)) => None,
                    Err(error) => return Err(error.into()),
                };
                LearningWriter::Person { actor, level }
            }
            PassSeat::StandIn { principal, level } => LearningWriter::StandIn {
                principal,
                level,
                root_role: sqlx::query_scalar(
                    "SELECT holder.role FROM department_roles AS holder
                     JOIN departments AS root ON root.company_id=holder.company_id AND root.id=holder.department_id
                     WHERE holder.company_id=$1 AND holder.principal_id=$2 AND root.is_root
                       AND holder.role IN ('owner','admin') ORDER BY holder.role DESC LIMIT 1",
                )
                .bind(scope.company.as_uuid())
                .bind(principal)
                .fetch_optional(&mut **tx)
                .await?,
            },
        }
    };
    let actor_provenance = writer.provenance_on(tx).await?;
    let actor_provenance_json = serde_json::to_value(&actor_provenance).map_err(|e| {
        LearningStepError::Storage(crate::app_error::AppError::Internal(e.to_string()))
    })?;

    let mut applied = Vec::new();
    let mut needs_review = Vec::new();
    let mut refused = Vec::new();
    let mut applied_source_ids: BTreeSet<Uuid> = BTreeSet::new();
    let mut needs_review_signal_ids: BTreeSet<Uuid> = BTreeSet::new();
    let mut raised_level = AccessLevel::PUBLIC;

    for (index, raw_change) in changes.iter().enumerate() {
        // Explicit `keep: false` drops the item without applying it (reviewed mode).
        if raw_change.get("keep").and_then(Value::as_bool) == Some(false) {
            continue;
        }

        // In reviewed mode, consume one matching canonical digest from the immutable DB decision.
        if let Some(ref mut approval) = approved {
            let Some(digest) = canonical_change_digest(raw_change) else {
                push_refused(
                    &mut refused,
                    index,
                    "learning.unapproved_change",
                    "Proposed change does not match any approved item.",
                );
                continue;
            };
            let matched = match approval.approved_digests.get_mut(&digest) {
                Some(count) if *count > 0 => {
                    *count -= 1;
                    true
                }
                _ => false,
            };
            if !matched {
                push_refused(
                    &mut refused,
                    index,
                    "learning.unapproved_change",
                    "Change does not match an approved item in the submitted decision.",
                );
                continue;
            }
        }

        // Parse & validate the item shape.
        let parsed = match parse_change(raw_change) {
            Ok(p) => p,
            Err((code, msg)) => {
                push_refused(&mut refused, index, code, &msg);
                continue;
            }
        };

        // Validate sources are all claimed by this run.
        let mut max_source_level = AccessLevel::PUBLIC;
        let mut bad_source = false;
        for sid in &parsed.sources {
            match claimed_signals.get(sid) {
                Some(sig) => {
                    if sig.access_level > max_source_level {
                        max_source_level = sig.access_level;
                    }
                }
                None => {
                    bad_source = true;
                    break;
                }
            }
        }
        if bad_source {
            push_refused(
                &mut refused,
                index,
                "learning.invalid_source",
                "Every source signal must be claimed by this analysis pass.",
            );
            continue;
        }

        // Validate scope belongs to department D (or a desk of D, or a workflow actively bound on a desk of D).
        if let Err((code, msg)) = validate_scope_ownership(&parsed, dept_id, &locked) {
            push_refused(&mut refused, index, code, &msg);
            continue;
        }

        // Validate level.
        let minimum_level = input_level.max(max_source_level);
        let effective_level = parsed.level.unwrap_or(minimum_level);
        if approved.is_some() {
            if effective_level < minimum_level && !writer.cleared(minimum_level) {
                push_refused(
                    &mut refused,
                    index,
                    "learning.level_below_source",
                    "Lowering level requires clearance for the complete analysis input.",
                );
                continue;
            }
            if !writer.cleared(effective_level) {
                push_refused(
                    &mut refused,
                    index,
                    "learning.not_authorized",
                    "Submitter is not cleared for the target learning access level.",
                );
                continue;
            }
        }

        // Validate `move_up` specific constraints.
        if parsed.op == "move_up" {
            if locked.parent_id.is_none() {
                push_refused(
                    &mut refused,
                    index,
                    "learning.no_parent_department",
                    "Root department has no parent department for move_up.",
                );
                continue;
            }
            let reason_trimmed =
                truncate_chars_trimmed(&parsed.rationale, limits::MAX_SUGGESTION_REASON_CHARS);
            if reason_trimmed.is_empty() {
                push_refused(
                    &mut refused,
                    index,
                    "learning.invalid_rationale",
                    "move_up requires a non-empty rationale.",
                );
                continue;
            }
        }

        // Load & validate target for edit/retire.
        let target_row = if matches!(parsed.op.as_str(), "edit" | "retire") {
            let Some(target_id) = parsed.target else {
                push_refused(
                    &mut refused,
                    index,
                    "learning.invalid_target",
                    "edit and retire require a target learning id.",
                );
                continue;
            };
            match load_active_target_on(tx, scope.company, target_id, &parsed.scope).await? {
                Some(t) => {
                    if approved.is_some() {
                        if !writer.cleared(t.access_level) {
                            push_refused(
                                &mut refused,
                                index,
                                "learning.not_authorized",
                                "Submitter lacks clearance for the target learning.",
                            );
                            continue;
                        }
                    } else if t.access_level > read_ceiling {
                        push_refused(
                            &mut refused,
                            index,
                            "learning.level_above_ceiling",
                            "Target learning is above this pass run's read ceiling.",
                        );
                        continue;
                    } else if t.access_level > raised_level {
                        raised_level = t.access_level;
                    }
                    if t.kind != parsed.kind {
                        push_refused(
                            &mut refused,
                            index,
                            "learning.invalid_target",
                            "Target learning kind does not match change kind.",
                        );
                        continue;
                    }
                    Some(t)
                }
                None => {
                    push_refused(
                        &mut refused,
                        index,
                        "learning.changed",
                        "Target learning is no longer active in this scope.",
                    );
                    continue;
                }
            }
        } else {
            None
        };

        // Check management authority for this scope.
        let manages_scope =
            writer_manages_scope_on(tx, scope.company, &writer, dept_id, &parsed.scope).await?;
        if approved.is_some() && !manages_scope {
            push_refused(
                &mut refused,
                index,
                "learning.not_authorized",
                "Submitter no longer manages this learning scope.",
            );
            continue;
        }

        if matches!(parsed.op.as_str(), "add" | "edit")
            && let LearningScope::Step {
                workflow_id,
                step_key,
            } = &parsed.scope
            && let Err(error) =
                sources.validate_learning(workflow_id.as_uuid(), step_key, parsed.label.as_deref())
        {
            push_refused(
                &mut refused,
                index,
                "learning.invalid_step",
                &error.to_string(),
            );
            continue;
        }

        // Check cap (for `add` only — `edit` replaces in place, `retire` removes, `move_up` writes parent signal).
        let cap_err = if parsed.op == "add" {
            check_add_cap_on(tx, scope.company, &parsed.scope, parsed.kind).await?
        } else {
            None
        };

        // In automatic mode, determine whether the item auto-applies or routes to needs_review.
        if approved.is_none() {
            let scope_auto = scope_is_auto(&parsed.scope, dept_id, &locked);
            let cleared = writer.cleared(effective_level)
                && target_row
                    .as_ref()
                    .is_none_or(|target| writer.cleared(target.access_level));
            let can_auto = scope_auto
                && !pass_external
                && parsed.op != "retire"
                && effective_level >= minimum_level
                && cleared
                && manages_scope
                && cap_err.is_none();
            if !can_auto {
                for sid in &parsed.sources {
                    needs_review_signal_ids.insert(*sid);
                }
                let scope_label = scope_display_label(
                    &parsed.scope,
                    dept_id,
                    &desk_scope.department_name,
                    &locked,
                );
                let mut item = build_review_item(
                    &parsed,
                    effective_level.max(minimum_level),
                    target_row.as_ref().map(|t| t.text.as_str()),
                    &scope_label,
                    pass_external,
                    minimum_level,
                );
                item["content_exact"] = json!(pass_exact);
                item["target_access_level"] = json!(
                    target_row
                        .as_ref()
                        .map(|target| target.access_level.as_i16())
                );
                if cap_err.is_some() {
                    item["reason"] = json!(FOLD_NEEDED_REASON);
                }
                if let Some(digest) = canonical_change_digest(&item) {
                    item["digest"] = json!(digest);
                }
                needs_review.push(item);
                continue;
            }
        } else if let Some((code, msg)) = cap_err {
            push_refused(&mut refused, index, code, &msg);
            continue;
        }

        // Apply the mutation!
        let origin_str = if approved.is_some() {
            "reviewed"
        } else {
            "automatic"
        };
        let decision_id_opt = approved.as_ref().map(|a| a.decision_id);
        let pass_run_opt = if approved.is_some() {
            None
        } else {
            Some(scope.run.as_uuid())
        };

        match parsed.op.as_str() {
            "add" => {
                let learning_id = insert_learning_from_pass_on(
                    tx,
                    scope.company,
                    &parsed.scope,
                    parsed.kind,
                    parsed.text.as_deref().unwrap_or(""),
                    parsed.label.as_deref(),
                    effective_level,
                    origin_str,
                    decision_id_opt,
                    pass_run_opt,
                    &actor_provenance_json,
                    None,
                )
                .await?;
                insert_learning_sources_on(
                    tx,
                    scope.company,
                    scope.run,
                    learning_id,
                    &parsed.sources,
                )
                .await?;
                applied_source_ids.extend(&parsed.sources);
                applied.push(json!({
                    "op": "add",
                    "scope": scope_to_json(&parsed.scope),
                    "learning_id": learning_id.to_string(),
                    "signal_id": null,
                    "target": null,
                    "origin": origin_str,
                }));
            }
            "edit" => {
                let target_id = parsed.target.expect("validated edit target");
                let retired = retire_active_learning_on(
                    tx,
                    scope.company,
                    target_id,
                    &actor_provenance_json,
                    LearningRetireReason::Superseded,
                    None,
                )
                .await?;
                if !retired {
                    push_refused(
                        &mut refused,
                        index,
                        "learning.changed",
                        "Target learning was retired concurrently.",
                    );
                    continue;
                }
                let learning_id = insert_learning_from_pass_on(
                    tx,
                    scope.company,
                    &parsed.scope,
                    parsed.kind,
                    parsed.text.as_deref().unwrap_or(""),
                    parsed.label.as_deref(),
                    effective_level,
                    origin_str,
                    decision_id_opt,
                    pass_run_opt,
                    &actor_provenance_json,
                    Some(target_id),
                )
                .await?;
                insert_learning_sources_on(
                    tx,
                    scope.company,
                    scope.run,
                    learning_id,
                    &parsed.sources,
                )
                .await?;
                applied_source_ids.extend(&parsed.sources);
                applied.push(json!({
                    "op": "edit",
                    "scope": scope_to_json(&parsed.scope),
                    "learning_id": learning_id.to_string(),
                    "signal_id": null,
                    "target": target_id.to_string(),
                    "origin": origin_str,
                }));
            }
            "retire" => {
                let target_id = parsed.target.expect("validated retire target");
                let retired = retire_active_learning_on(
                    tx,
                    scope.company,
                    target_id,
                    &actor_provenance_json,
                    LearningRetireReason::PassReviewed,
                    Some(run_id),
                )
                .await?;
                if !retired {
                    push_refused(
                        &mut refused,
                        index,
                        "learning.changed",
                        "Target learning was retired concurrently.",
                    );
                    continue;
                }
                applied_source_ids.extend(&parsed.sources);
                applied.push(json!({
                    "op": "retire",
                    "scope": scope_to_json(&parsed.scope),
                    "learning_id": null,
                    "signal_id": null,
                    "target": target_id.to_string(),
                    "origin": origin_str,
                }));
            }
            "move_up" => {
                let parent_id = locked.parent_id.expect("validated parent_id");
                let reason_trimmed =
                    truncate_chars_trimmed(&parsed.rationale, limits::MAX_SUGGESTION_REASON_CHARS);
                let signal_id = insert_parent_suggestion_on(
                    tx,
                    scope.company,
                    parent_id,
                    desk_scope.channel_id,
                    scope.run.as_uuid(),
                    parsed.text.as_deref().unwrap_or(""),
                    &reason_trimmed,
                    pass_external,
                    pass_exact,
                    effective_level,
                )
                .await?;
                let Some(signal_id) = signal_id else {
                    push_refused(
                        &mut refused,
                        index,
                        "learning.parent_queue_full",
                        "The parent department's feedback queue is full.",
                    );
                    continue;
                };
                applied_source_ids.extend(&parsed.sources);
                applied.push(json!({
                    "op": "move_up",
                    "scope": scope_to_json(&parsed.scope),
                    "learning_id": null,
                    "signal_id": signal_id.to_string(),
                    "target": null,
                    "origin": origin_str,
                }));
            }
            _ => {}
        }
    }

    // Process proposed folds (`05` Batch B #2–3, `FBL-P05-G1-F3`).
    // Folds ALWAYS go to human review in unreviewed mode, whatever the mode.
    let mut applied_folds = Vec::new();
    let mut needs_review_folds = Vec::new();
    let mut refused_folds = Vec::new();

    for (fold_idx, raw_fold) in folds.iter().enumerate() {
        if raw_fold.get("keep").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        if let Some(ref mut approval) = approved {
            let Some(digest) = canonical_fold_digest(raw_fold) else {
                push_refused(
                    &mut refused_folds,
                    fold_idx,
                    "learning.unapproved_change",
                    "Proposed fold does not match any approved fold item.",
                );
                continue;
            };
            let matched = match approval.approved_fold_digests.get_mut(&digest) {
                Some(count) if *count > 0 => {
                    *count -= 1;
                    true
                }
                _ => false,
            };
            if !matched {
                push_refused(
                    &mut refused_folds,
                    fold_idx,
                    "learning.unapproved_change",
                    "Fold does not match an approved fold item in the submitted decision.",
                );
                continue;
            }
        }

        let parsed_fold = match parse_fold(raw_fold) {
            Ok(p) => p,
            Err((code, msg)) => {
                push_refused(&mut refused_folds, fold_idx, code, &msg);
                continue;
            }
        };

        if let Err((code, msg)) =
            validate_fold_scope_ownership(&parsed_fold.scope, dept_id, &locked)
        {
            push_refused(&mut refused_folds, fold_idx, code, &msg);
            continue;
        }

        if approved.is_none()
            && super::declines::fold_declined_on(
                tx,
                scope.company,
                dept_id,
                &parsed_fold.scope,
                read_ceiling,
                parsed_fold.absorbs.iter().map(|id| id.as_uuid()),
            )
            .await?
        {
            push_refused(
                &mut refused_folds,
                fold_idx,
                "learning.fold_declined",
                "A reviewer already declined this fold for the current set of learnings.",
            );
            continue;
        }

        if let Some(ref approval) = approved {
            let Some(proposed_level) = fold_identity(raw_fold)
                .and_then(|identity| approval.proposed_fold_levels.get(&identity))
                .copied()
            else {
                push_refused(
                    &mut refused_folds,
                    fold_idx,
                    "learning.unapproved_change",
                    "Fold scope and sources must match the original proposal.",
                );
                continue;
            };
            let manages_scope =
                writer_manages_scope_on(tx, scope.company, &writer, dept_id, &parsed_fold.scope)
                    .await?;
            if !manages_scope {
                push_refused(
                    &mut refused_folds,
                    fold_idx,
                    "learning.not_authorized",
                    "Submitter no longer manages this fold scope.",
                );
                continue;
            }
            // Execute fold atomically inside a SAVEPOINT so `learning.changed` rolls back cleanly.
            let mut sp = tx.begin().await?;
            match apply_fold_on(
                &mut sp,
                scope.company,
                &writer,
                Some(ReviewedFold {
                    decision_id: approval.decision_id,
                    input_level: fold_input_level.max(proposed_level),
                }),
                &parsed_fold.scope,
                &parsed_fold.target,
                &parsed_fold.instructions,
                &parsed_fold.absorbs,
                &sources,
            )
            .await
            {
                Ok(res) => {
                    sp.commit().await?;
                    applied_folds.push(json!({
                        "scope": scope_to_json(&parsed_fold.scope),
                        "skill_id": res.skill_id.to_string(),
                        "skill_slug": res.skill_slug,
                        "revision_id": res.revision_id.to_string(),
                        "revision_number": res.revision_number,
                        "retired_learnings": res.retired_learnings.iter().map(|id| id.as_uuid().to_string()).collect::<Vec<_>>(),
                    }));
                }
                Err(err) => {
                    sp.rollback().await?;
                    let msg = err.to_string();
                    let code = if msg.contains(LEARNING_CHANGED_CODE) {
                        LEARNING_CHANGED_CODE
                    } else if msg.contains("skill.too_large_for_step") {
                        "skill.too_large_for_step"
                    } else if msg.contains("skill.tools_on_layer") {
                        "skill.tools_on_layer"
                    } else {
                        "learning.fold_refused"
                    };
                    push_refused(&mut refused_folds, fold_idx, code, &msg);
                }
            }
        } else {
            // Unreviewed mode: NEVER auto-apply a fold; validate read_ceiling and route to review.
            let absorb_uuids: Vec<Uuid> =
                parsed_fold.absorbs.iter().map(|id| id.as_uuid()).collect();
            let rows: Vec<(Uuid, i16, String)> = sqlx::query_as(
                "SELECT id, access_level::smallint, state FROM learnings \
                  WHERE company_id = $1 AND id = ANY($2)",
            )
            .bind(scope.company.as_uuid())
            .bind(&absorb_uuids)
            .fetch_all(&mut **tx)
            .await?;
            if rows.len() != absorb_uuids.len() || rows.iter().any(|(_, _, st)| st != "active") {
                push_refused(
                    &mut refused_folds,
                    fold_idx,
                    LEARNING_CHANGED_CODE,
                    "One or more absorbed learnings are no longer active.",
                );
                continue;
            }
            // The model names these IDs: every absorbed learning must belong to the fold's scope,
            // and an existing target must be a fold target of it, before any of their text is
            // copied into the review (`FBL-P05-B1-F3`).
            let in_scope =
                super::learnings_in_scope_on(tx, scope.company, &parsed_fold.scope, &absorb_uuids)
                    .await?;
            let target_in_scope = match &parsed_fold.target {
                FoldTarget::Existing { skill_id, .. } => {
                    super::fold_target_in_scope_on(
                        tx,
                        scope.company,
                        dept_id.as_uuid(),
                        &parsed_fold.scope,
                        *skill_id,
                    )
                    .await?
                }
                FoldTarget::New { .. } => true,
            };
            if in_scope.len() != absorb_uuids.len() || !target_in_scope {
                push_refused(
                    &mut refused_folds,
                    fold_idx,
                    FOLD_OUT_OF_SCOPE_CODE,
                    "A fold may absorb only learnings of its scope into a skill that scope owns.",
                );
                continue;
            }
            let mut max_absorbed_level = AccessLevel::PUBLIC;
            let mut above_ceiling = false;
            for (_, raw_lvl, _) in &rows {
                let lvl =
                    AccessLevel::try_from(*raw_lvl).map_err(|_| LearningStepError::InvalidInput)?;
                if lvl > read_ceiling {
                    above_ceiling = true;
                    break;
                }
                if lvl > max_absorbed_level {
                    max_absorbed_level = lvl;
                }
            }
            if above_ceiling {
                push_refused(
                    &mut refused_folds,
                    fold_idx,
                    "learning.level_above_ceiling",
                    "An absorbed learning is above this pass run's read ceiling.",
                );
                continue;
            }
            if max_absorbed_level > raised_level {
                raised_level = max_absorbed_level;
            }

            let (skill_name, current_instructions, target_level) = match &parsed_fold.target {
                FoldTarget::Existing {
                    skill_id,
                    expected_revision_id,
                } => {
                    let row: Option<(Uuid, String, String, i16)> = sqlx::query_as(
                        "SELECT s.current_revision_id, rev.name, rev.instructions, rev.access_level::smallint \
                           FROM skills AS s \
                           JOIN skill_revisions AS rev ON rev.id = s.current_revision_id \
                          WHERE s.company_id = $1 AND s.id = $2",
                    )
                    .bind(scope.company.as_uuid())
                    .bind(skill_id)
                    .fetch_optional(&mut **tx)
                    .await?;
                    let Some((cur_rev, name, cur_instr, level)) = row else {
                        push_refused(
                            &mut refused_folds,
                            fold_idx,
                            LEARNING_CHANGED_CODE,
                            "Target skill no longer exists.",
                        );
                        continue;
                    };
                    if cur_rev != *expected_revision_id {
                        push_refused(
                            &mut refused_folds,
                            fold_idx,
                            LEARNING_CHANGED_CODE,
                            "Target skill moved to a newer revision since gather.",
                        );
                        continue;
                    }
                    let level = AccessLevel::try_from(level)
                        .map_err(|_| LearningStepError::InvalidInput)?;
                    if level > read_ceiling {
                        push_refused(
                            &mut refused_folds,
                            fold_idx,
                            "learning.level_above_ceiling",
                            "The target skill revision is above this pass run's read ceiling.",
                        );
                        continue;
                    }
                    (name, Some(cur_instr), level)
                }
                FoldTarget::New { name, .. } => {
                    let target_layer = match &parsed_fold.scope {
                        LearningScope::Department { department_id } => {
                            LayerSkillTarget::Department {
                                department_id: department_id.as_uuid(),
                            }
                        }
                        LearningScope::Desk { channel_id } => LayerSkillTarget::Desk {
                            channel_id: *channel_id,
                        },
                        LearningScope::Step {
                            workflow_id,
                            step_key,
                        } => LayerSkillTarget::Step {
                            workflow_id: workflow_id.as_uuid(),
                            step_key: step_key.clone(),
                        },
                    };
                    let existing_count: i64 = match &target_layer {
                        LayerSkillTarget::Department { department_id } => sqlx::query_scalar(
                            "SELECT COUNT(*)::bigint FROM layer_skills \
                              WHERE company_id = $1 AND layer = 'department' AND department_id = $2",
                        )
                        .bind(scope.company.as_uuid())
                        .bind(department_id)
                        .fetch_one(&mut **tx)
                        .await?,
                        LayerSkillTarget::Desk { channel_id } => sqlx::query_scalar(
                            "SELECT COUNT(*)::bigint FROM layer_skills \
                              WHERE company_id = $1 AND layer = 'desk' AND channel_id = $2",
                        )
                        .bind(scope.company.as_uuid())
                        .bind(channel_id)
                        .fetch_one(&mut **tx)
                        .await?,
                        LayerSkillTarget::Step {
                            workflow_id,
                            step_key,
                        } => sqlx::query_scalar(
                            "SELECT COUNT(*)::bigint FROM layer_skills \
                              WHERE company_id = $1 AND layer = 'step' \
                                AND workflow_id = $2 AND step_key = $3",
                        )
                        .bind(scope.company.as_uuid())
                        .bind(workflow_id)
                        .bind(step_key)
                        .fetch_one(&mut **tx)
                        .await?,
                    };
                    if usize::try_from(existing_count).unwrap_or(usize::MAX)
                        >= MAX_LAYER_SKILLS_PER_TARGET
                    {
                        push_refused(
                            &mut refused_folds,
                            fold_idx,
                            "skill.layer_cap_reached",
                            "Scope already has the maximum number of attached layer skills.",
                        );
                        continue;
                    }
                    (name.clone(), None, AccessLevel::PUBLIC)
                }
            };
            let required_level = fold_input_level.max(max_absorbed_level).max(target_level);
            raised_level = raised_level.max(required_level);

            let scope_label = scope_display_label(
                &parsed_fold.scope,
                dept_id,
                &desk_scope.department_name,
                &locked,
            );
            let mut fold_item = json!({
                "scope": scope_to_json(&parsed_fold.scope),
                "target": fold_target_to_json(&parsed_fold.target),
                "instructions": parsed_fold.instructions,
                "absorbs": absorb_uuids.iter().map(Uuid::to_string).collect::<Vec<_>>(),
                "rationale": parsed_fold.rationale,
                "scope_label": scope_label,
                "skill_name": skill_name,
                "current_instructions": current_instructions,
                "max_absorbed_level": max_absorbed_level.as_i16(),
                "required_access_level": required_level.as_i16(),
            });
            if let Some(digest) = canonical_fold_digest(&fold_item) {
                fold_item["digest"] = json!(digest);
            }
            needs_review_folds.push(fold_item);
        }
    }

    if raised_level > AccessLevel::PUBLIC {
        knowledge::raise_content_level_on(tx, scope.company, scope.run, raised_level).await?;
    }

    let mut to_handle = applied_source_ids;
    to_handle.retain(|id| !needs_review_signal_ids.contains(id));
    update_signal_disposition(
        tx,
        scope.company,
        run_id,
        dept_id,
        &to_handle,
        SignalDisposition::Applied,
    )
    .await?;

    let mut dismissals: Vec<Uuid> = Vec::new();
    let mut dismissal_refusal = None;
    let mut refused_signal_ids = BTreeSet::new();
    if let Some(approval) = &approved {
        let authorized = writer_manages_scope_on(
            tx,
            scope.company,
            &writer,
            dept_id,
            &LearningScope::Department {
                department_id: dept_id,
            },
        )
        .await?
            && writer.cleared(input_level);
        if authorized {
            let ids = approval
                .dismissals
                .difference(&cited)
                .filter(|id| claimed_signals.contains_key(id) && !to_handle.contains(id))
                .copied()
                .collect();
            update_signal_disposition(
                tx,
                scope.company,
                run_id,
                dept_id,
                &ids,
                SignalDisposition::Dismissed,
            )
            .await?;
        } else if !approval.dismissals.is_empty() {
            dismissal_refusal =
                Some("The reviewer no longer has authority to dismiss this feedback.");
            refused_signal_ids.extend(
                approval
                    .dismissals
                    .iter()
                    .filter(|id| claimed_signals.contains_key(id) && !to_handle.contains(id))
                    .copied(),
            );
        }
    } else {
        dismissals.extend(
            proposed_dismissals
                .difference(&cited)
                .filter(|id| claimed_signals.contains_key(id))
                .copied(),
        );
    }

    refused_signal_ids.extend(
        cited
            .iter()
            .filter(|id| !to_handle.contains(id) && !needs_review_signal_ids.contains(id))
            .copied(),
    );
    let needs_review_signal_ids_json: Vec<Value> = needs_review_signal_ids
        .iter()
        .map(|id| json!(id.to_string()))
        .collect();
    let output = json!({
        "applied": applied,
        "needs_review": needs_review,
        "refused": refused,
        "applied_folds": applied_folds,
        "needs_review_folds": needs_review_folds,
        "refused_folds": refused_folds,
        "needs_review_signal_ids": needs_review_signal_ids_json,
        "dismissals": dismissals,
        "dismissal_refusal": dismissal_refusal,
        "refused_signal_ids": refused_signal_ids,
    });

    save_receipt_on(
        &mut *tx,
        scope.company,
        scope.run,
        scope.execution,
        APPLY_KIND,
        &output,
        raised_level,
    )
    .await?;
    ensure_live(&mut *tx, claim, bound).await?;
    Ok(output)
}

struct LockedScopes {
    dept_mode: LearningMode,
    parent_id: Option<DepartmentId>,
    /// Desks belonging to D: channel_id -> (name, effective_mode).
    dept_desks: BTreeMap<Uuid, (String, LearningMode)>,
    /// Active desk bindings per referenced workflow: workflow_id -> Vec<(channel_id, dept_id, effective_mode)>.
    workflow_bindings: BTreeMap<WorkflowId, Vec<(Uuid, DepartmentId, LearningMode)>>,
}

async fn acquire_scope_locks_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    dept_id: DepartmentId,
    referenced_workflows: &BTreeSet<WorkflowId>,
    has_move_up: bool,
) -> Result<LockedScopes, LearningStepError> {
    let wf_ids: Vec<Uuid> = referenced_workflows.iter().map(|w| w.as_uuid()).collect();
    for attempt in 0..2 {
        let mut sp = sqlx::Acquire::begin(&mut **tx).await?;
        let pre_parent: Option<Uuid> = if has_move_up {
            let pid: Option<Uuid> = sqlx::query_scalar(
                "SELECT parent_id FROM departments WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(dept_id.as_uuid())
            .fetch_optional(&mut *sp)
            .await?
            .flatten();
            if let Some(pid) = pid {
                sqlx::query(
                    "SELECT pg_advisory_xact_lock(\
                        hashtextextended('learning_signals:' || $1::text || ':' || $2::text, 0))",
                )
                .bind(company.as_uuid())
                .bind(pid)
                .execute(&mut *sp)
                .await?;
            }
            pid
        } else {
            None
        };

        // Discover D's chain + any sibling departments owning desks bound to referenced workflows.
        let mut dept_lock_ids: BTreeSet<Uuid> = sqlx::query_scalar::<_, Uuid>(
            "WITH RECURSIVE \
               ancestors(id, parent_id, depth) AS ( \
                   SELECT id, parent_id, 1 FROM departments WHERE company_id = $1 AND id = $2 \
                   UNION ALL \
                   SELECT d.id, d.parent_id, a.depth + 1 \
                     FROM departments AS d JOIN ancestors AS a \
                       ON d.company_id = $1 AND d.id = a.parent_id \
                    WHERE a.depth < $3 \
               ), \
               descendants(id, depth) AS ( \
                   SELECT id, 1 FROM departments WHERE company_id = $1 AND id = $2 \
                   UNION ALL \
                   SELECT c.id, d.depth + 1 \
                     FROM departments AS c JOIN descendants AS d \
                       ON c.company_id = $1 AND c.parent_id = d.id \
                    WHERE d.depth < $3 \
               ) \
             SELECT id FROM ancestors UNION SELECT id FROM descendants",
        )
        .bind(company.as_uuid())
        .bind(dept_id.as_uuid())
        .bind(MAX_DEPARTMENT_DEPTH as i32)
        .fetch_all(&mut *sp)
        .await?
        .into_iter()
        .collect();

        let bound_desks_pre: Vec<(Uuid, Uuid)> = if !wf_ids.is_empty() {
            sqlx::query_as(
                "SELECT DISTINCT channel.id, channel.department_id \
                   FROM workflow_bindings AS binding \
                   JOIN workflow_binding_revisions AS rev \
                     ON rev.company_id = binding.company_id \
                    AND rev.binding_id = binding.id \
                    AND rev.revision = binding.configuration_revision \
                   JOIN workflow_versions AS ver \
                     ON ver.company_id = rev.company_id \
                    AND ver.id = rev.version_id \
                   JOIN channels AS channel \
                     ON channel.company_id = binding.company_id \
                    AND channel.id = binding.channel_id \
                  WHERE binding.company_id = $1 \
                    AND binding.active = true \
                    AND binding.channel_id IS NOT NULL \
                    AND channel.kind = 'desk' \
                    AND ver.workflow_id = ANY($2)",
            )
            .bind(company.as_uuid())
            .bind(&wf_ids)
            .fetch_all(&mut *sp)
            .await?
        } else {
            Vec::new()
        };
        for (_, other_dept) in &bound_desks_pre {
            dept_lock_ids.insert(*other_dept);
        }

        // Lock departments in strict ORDER BY id ASC FOR UPDATE.
        let dept_id_vec: Vec<Uuid> = dept_lock_ids.iter().copied().collect();
        #[derive(sqlx::FromRow)]
        struct LockedDept {
            id: Uuid,
            parent_id: Option<Uuid>,
            archived: bool,
            learning_mode: String,
        }
        let locked_depts: Vec<LockedDept> = sqlx::query_as(
            "SELECT id, parent_id, (archived_at IS NOT NULL) AS archived, learning_mode \
               FROM departments \
              WHERE company_id = $1 AND id = ANY($2) \
              ORDER BY id ASC \
              FOR UPDATE",
        )
        .bind(company.as_uuid())
        .bind(&dept_id_vec)
        .fetch_all(&mut *sp)
        .await?;

        let Some(target_dept) = locked_depts.iter().find(|d| d.id == dept_id.as_uuid()) else {
            return Err(LearningStepError::ScopeUnavailable);
        };
        if target_dept.archived {
            return Err(LearningStepError::ScopeUnavailable);
        }
        if has_move_up && target_dept.parent_id != pre_parent {
            if attempt == 0 {
                sp.rollback().await?;
                continue;
            }
            return Err(LearningStepError::Storage(
                crate::app_error::AppError::Conflict(
                    "Department parent changed concurrently during learning.apply".into(),
                ),
            ));
        }

        // Discover and lock channels in strict ORDER BY id ASC FOR UPDATE.
        let mut channel_ids: BTreeSet<Uuid> = sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM channels \
              WHERE company_id = $1 AND department_id = $2 AND kind = 'desk'",
        )
        .bind(company.as_uuid())
        .bind(dept_id.as_uuid())
        .fetch_all(&mut *sp)
        .await?
        .into_iter()
        .collect();
        for (cid, _) in &bound_desks_pre {
            channel_ids.insert(*cid);
        }
        let channel_vec: Vec<Uuid> = channel_ids.iter().copied().collect();
        #[derive(sqlx::FromRow)]
        struct LockedChannel {
            id: Uuid,
            department_id: Uuid,
            name: String,
            effective_mode: String,
        }
        let locked_channels: Vec<LockedChannel> = if !channel_vec.is_empty() {
            sqlx::query_as(
                "SELECT id, department_id, name, \
                        public.learning_mode_effective(company_id, id) AS effective_mode \
                   FROM channels \
                  WHERE company_id = $1 AND id = ANY($2) \
                  ORDER BY id ASC \
                  FOR UPDATE",
            )
            .bind(company.as_uuid())
            .bind(&channel_vec)
            .fetch_all(&mut *sp)
            .await?
        } else {
            Vec::new()
        };

        // Lock referenced workflow_definitions in strict ORDER BY id ASC FOR UPDATE.
        if !wf_ids.is_empty() {
            let mut sorted_wf = wf_ids.clone();
            sorted_wf.sort();
            sqlx::query(
                "SELECT id FROM workflow_definitions \
                  WHERE company_id = $1 AND id = ANY($2) \
                  ORDER BY id ASC \
                  FOR UPDATE",
            )
            .bind(company.as_uuid())
            .bind(&sorted_wf)
            .fetch_all(&mut *sp)
            .await?;
        }

        // Re-check active desk bindings of referenced workflows under locks.
        let mut workflow_bindings: BTreeMap<WorkflowId, Vec<(Uuid, DepartmentId, LearningMode)>> =
            BTreeMap::new();
        if !wf_ids.is_empty() {
            let current_bindings: Vec<(Uuid, Uuid, Uuid)> = sqlx::query_as(
                "SELECT DISTINCT ver.workflow_id, channel.id, channel.department_id \
                   FROM workflow_bindings AS binding \
                   JOIN workflow_binding_revisions AS rev \
                     ON rev.company_id = binding.company_id \
                    AND rev.binding_id = binding.id \
                    AND rev.revision = binding.configuration_revision \
                   JOIN workflow_versions AS ver \
                     ON ver.company_id = rev.company_id \
                    AND ver.id = rev.version_id \
                   JOIN channels AS channel \
                     ON channel.company_id = binding.company_id \
                    AND channel.id = binding.channel_id \
                  WHERE binding.company_id = $1 \
                    AND binding.active = true \
                    AND binding.channel_id IS NOT NULL \
                    AND channel.kind = 'desk' \
                    AND ver.workflow_id = ANY($2)",
            )
            .bind(company.as_uuid())
            .bind(&wf_ids)
            .fetch_all(&mut *sp)
            .await?;

            let unlocked = current_bindings
                .iter()
                .any(|(_, cid, did)| !channel_ids.contains(cid) || !dept_lock_ids.contains(did));
            if unlocked {
                if attempt == 0 {
                    sp.rollback().await?;
                    continue;
                }
                return Err(LearningStepError::Storage(
                    crate::app_error::AppError::Conflict(
                        "Workflow bindings changed concurrently during learning.apply".into(),
                    ),
                ));
            }
            let mode_by_channel: BTreeMap<Uuid, LearningMode> = locked_channels
                .iter()
                .filter_map(|c| LearningMode::parse(&c.effective_mode).map(|m| (c.id, m)))
                .collect();
            for (wf_id, cid, did) in current_bindings {
                let mode = mode_by_channel
                    .get(&cid)
                    .copied()
                    .unwrap_or(LearningMode::Off);
                workflow_bindings
                    .entry(WorkflowId::new(wf_id))
                    .or_default()
                    .push((cid, DepartmentId::new(did), mode));
            }
        }

        let dept_mode = LearningMode::parse(&target_dept.learning_mode)
            .ok_or(LearningStepError::InvalidInput)?;
        let parent_id = target_dept.parent_id.map(DepartmentId::new);
        let mut dept_desks = BTreeMap::new();
        for ch in locked_channels {
            if ch.department_id == dept_id.as_uuid()
                && let Some(mode) = LearningMode::parse(&ch.effective_mode)
            {
                dept_desks.insert(ch.id, (ch.name, mode));
            }
        }

        sp.commit().await?;
        return Ok(LockedScopes {
            dept_mode,
            parent_id,
            dept_desks,
            workflow_bindings,
        });
    }
    Err(LearningStepError::Storage(
        crate::app_error::AppError::Conflict("Could not stabilize learning.apply locks".into()),
    ))
}

enum SignalDisposition {
    Applied,
    Dismissed,
}

async fn update_signal_disposition(
    db: &mut sqlx::PgConnection,
    company: CompanyId,
    run: Uuid,
    department: DepartmentId,
    ids: &BTreeSet<Uuid>,
    disposition: SignalDisposition,
) -> Result<(), LearningStepError> {
    if ids.is_empty() {
        return Ok(());
    }
    let ids = ids.iter().copied().collect::<Vec<_>>();
    sqlx::query(
        "UPDATE learning_signals SET state = $5, handled_at = clock_timestamp() \
          WHERE company_id = $1 AND pass_run_id = $2 AND department_id = $3 \
            AND id = ANY($4) AND state = 'claimed'",
    )
    .bind(company.as_uuid())
    .bind(run)
    .bind(department.as_uuid())
    .bind(ids)
    .bind(match disposition {
        SignalDisposition::Applied => "handled",
        SignalDisposition::Dismissed => "dismissed",
    })
    .execute(db)
    .await?;
    Ok(())
}

async fn load_approved_decision_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    run: crate::domain::workflow::RunId,
    step_name: &str,
) -> Result<ApprovedContext, LearningStepError> {
    #[derive(sqlx::FromRow)]
    struct DecisionRow {
        id: Uuid,
        choice: Option<String>,
        submitted_by: Option<Uuid>,
        data: Option<Value>,
        proposal: Option<Value>,
        sandbox_control_id: Option<Uuid>,
    }
    let Some(row) = sqlx::query_as::<_, DecisionRow>(
        "SELECT decision.id, decision.choice, decision.submitted_by, decision.data, \
                execution.frozen_inputs->'proposal' AS proposal, decision.sandbox_control_id \
           FROM workflow_decisions AS decision \
           JOIN workflow_executions AS execution \
             ON execution.company_id = decision.company_id \
            AND execution.run_id = decision.run_id \
            AND execution.id = decision.execution_id \
          WHERE decision.company_id = $1 \
            AND decision.run_id = $2 \
            AND execution.step_id = $3 \
            AND decision.subject_kind = 'business' \
          ORDER BY execution.activation DESC \
          LIMIT 1",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(step_name)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Err(LearningStepError::ApprovalRequired);
    };

    if row.choice.as_deref() != Some("approve") {
        return Err(LearningStepError::ApprovalRequired);
    }
    let (Some(principal_id), Some(data)) = (row.submitted_by, row.data) else {
        return Err(LearningStepError::ApprovalRequired);
    };

    let writer = if let Some(control) = row.sandbox_control_id {
        sandbox_review_writer_on(tx, company, run, row.id, control, principal_id, &data).await?
    } else {
        if sandbox_run::is_sandbox_on(tx, company).await? {
            return Err(LearningStepError::ApprovalRequired);
        }
        let submitter_user_id: Option<Uuid> = sqlx::query_scalar(
            "SELECT user_id FROM principals
             WHERE company_id=$1 AND id=$2 AND kind='person'",
        )
        .bind(company.as_uuid())
        .bind(principal_id)
        .fetch_optional(&mut **tx)
        .await?
        .flatten();
        let actor = WorkflowActor::authenticated(
            submitter_user_id.ok_or(LearningStepError::ApprovalRequired)?,
        )
        .map_err(|_| LearningStepError::ApprovalRequired)?;
        let level = authority::authorize_person_read_on(tx, company, actor)
            .await
            .map_err(|_| LearningStepError::ApprovalRequired)?;
        LearningWriter::Person {
            actor,
            level: Some(level),
        }
    };

    let items = data
        .get("items")
        .and_then(Value::as_array)
        .ok_or(LearningStepError::ApprovalRequired)?;
    let mut approved_digests: BTreeMap<String, usize> = BTreeMap::new();
    for item in items {
        if item.get("keep").and_then(Value::as_bool) == Some(false) {
            continue;
        }
        if let Some(digest) = canonical_change_digest(item) {
            *approved_digests.entry(digest).or_insert(0) += 1;
        }
    }

    let mut approved_fold_digests: BTreeMap<String, usize> = BTreeMap::new();
    if let Some(folds) = data.get("folds").and_then(Value::as_array) {
        for fold in folds {
            if fold.get("keep").and_then(Value::as_bool) == Some(false) {
                continue;
            }
            if let Some(digest) = canonical_fold_digest(fold) {
                *approved_fold_digests.entry(digest).or_insert(0) += 1;
            }
        }
    }

    let proposed_fold_levels = row
        .proposal
        .as_ref()
        .and_then(|proposal| proposal.get("folds"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|fold| {
            let identity = fold_identity(fold)?;
            let level = AccessLevel::try_from(
                i16::try_from(fold.get("required_access_level")?.as_i64()?).ok()?,
            )
            .ok()?;
            Some((identity, level))
        })
        .collect();
    let dismissals = row
        .proposal
        .as_ref()
        .and_then(|proposal| proposal.get("dismissals"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().and_then(|raw| Uuid::parse_str(raw).ok()))
        .collect();

    Ok(ApprovedContext {
        dismissals,
        decision_id: row.id,
        writer,
        approved_digests,
        approved_fold_digests,
        proposed_fold_levels,
    })
}

async fn sandbox_review_writer_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    run: RunId,
    decision: Uuid,
    control: Uuid,
    principal: Uuid,
    data: &Value,
) -> Result<LearningWriter, LearningStepError> {
    let expected: Option<(Uuid, i16)> = sqlx::query_as(
        "SELECT receipt.author_membership_id,GREATEST(run.content_level,receipt.content_level)::smallint
           FROM sandbox_control_receipts AS receipt
           JOIN workflow_decisions AS decision ON decision.company_id=receipt.company_id
             AND decision.id=receipt.target_decision_id AND decision.sandbox_control_id=receipt.id
           JOIN workflow_runs AS run ON run.company_id=decision.company_id AND run.id=decision.run_id
           JOIN sandbox_companies AS sandbox ON sandbox.company_id=receipt.company_id
          WHERE receipt.company_id=$1 AND receipt.id=$2 AND decision.id=$3 AND run.id=$4
            AND receipt.author_principal_id=$5 AND decision.submitted_by=$5 AND receipt.kind='decision'
            AND receipt.target_wait_id=decision.wait_id AND receipt.decision_revision=decision.revision-1
            AND receipt.accepted_xact=decision.submitted_xact AND receipt.logical_key=decision.command_key
            AND receipt.fingerprint=sha256(convert_to(decision.command_fingerprint,'UTF8'))
            AND sandbox.status='ready' AND sandbox.expires_at>clock_timestamp()
            AND (receipt.eval_run_id IS NULL OR receipt.eval_run_id=sandbox.locked_by_eval_run_id)",
    )
    .bind(company.as_uuid())
    .bind(control)
    .bind(decision)
    .bind(run.as_uuid())
    .bind(principal)
    .fetch_optional(&mut **tx)
    .await?;
    let (membership, floor) = expected.ok_or(LearningStepError::ApprovalRequired)?;
    let (current, level, root_role) =
        sandbox_reviewer_on(tx, company.as_uuid(), decision, principal)
            .await
            .map_err(|error| match error {
                crate::app_error::AppError::NotFound(_) => LearningStepError::ApprovalRequired,
                other => other.into(),
            })?;
    if current != membership || level.as_i16() < floor {
        return Err(LearningStepError::ApprovalRequired);
    }
    let eligible: bool = sqlx::query_scalar(
        "SELECT $4=ANY(public.workflow_learning_review_managers($1,$2,$3))
            AND public.workflow_learning_review_items_allowed($1,$4,$5,$6,$7)",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(decision)
    .bind(principal)
    .bind(root_role.as_deref().unwrap_or("member"))
    .bind(level.as_i16())
    .bind(data)
    .fetch_one(&mut **tx)
    .await?;
    if !eligible {
        return Err(LearningStepError::ApprovalRequired);
    }
    Ok(LearningWriter::StandIn {
        principal,
        level,
        root_role,
    })
}

async fn prefetch_sources_on(
    tx: &mut Transaction<'_, Postgres>,
    fence: WorkflowFence,
) -> Result<WorkflowSources, LearningStepError> {
    let scope = fence.scope;
    let input: Option<Value> = sqlx::query_scalar(
        "SELECT execution.frozen_inputs
           FROM workflow_executions AS execution
          WHERE execution.company_id = $1 AND execution.run_id = $2 AND execution.id = $3
            AND NOT EXISTS (SELECT 1 FROM learning_step_receipts AS receipt
             WHERE receipt.company_id = execution.company_id AND receipt.run_id = execution.run_id
               AND receipt.execution_id = execution.id)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    .flatten();
    let items = |key| {
        input
            .as_ref()
            .and_then(|input| input[key].as_array())
            .map_or(&[][..], Vec::as_slice)
    };
    let workflows: Vec<_> = collect_referenced_workflows(items("changes"), items("folds"))
        .into_iter()
        .map(WorkflowId::as_uuid)
        .collect();
    Ok(WorkflowSources::load_on(tx, scope.company, &workflows).await?)
}

pub(super) fn fold_identity(fold: &Value) -> Option<String> {
    let mut identity = fold.as_object()?.clone();
    identity.insert("instructions".to_owned(), json!("-"));
    canonical_fold_digest(&Value::Object(identity))
}

struct ParsedChange {
    op: String,
    scope: LearningScope,
    target: Option<Uuid>,
    kind: LearningKind,
    text: Option<String>,
    label: Option<String>,
    level: Option<AccessLevel>,
    sources: Vec<Uuid>,
    rationale: String,
}

/// Refusal code for a model-proposed fold naming learnings or a skill outside its scope.
pub(super) const FOLD_OUT_OF_SCOPE_CODE: &str = "learning.fold_out_of_scope";

fn parse_change(raw: &Value) -> Result<ParsedChange, (&'static str, String)> {
    let obj = raw.as_object().ok_or((
        "learning.invalid_change",
        "Change must be an object.".into(),
    ))?;
    let op = obj
        .get("op")
        .and_then(Value::as_str)
        .filter(|op| matches!(*op, "add" | "edit" | "retire" | "move_up"))
        .ok_or((
            "learning.invalid_op",
            "Unsupported learning operation.".into(),
        ))?
        .to_owned();
    let scope = parse_scope(obj.get("scope"))?;
    let kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .and_then(LearningKind::parse)
        .ok_or(("learning.invalid_kind", "Invalid learning kind.".into()))?;
    let target = match obj.get("target") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(
            Uuid::parse_str(s)
                .map_err(|_| ("learning.invalid_target", "Invalid target UUID.".into()))?,
        ),
        _ => return Err(("learning.invalid_target", "Invalid target UUID.".into())),
    };
    let text = match op.as_str() {
        "add" | "edit" | "move_up" => {
            let raw_text = obj
                .get("text")
                .and_then(Value::as_str)
                .ok_or(("learning.invalid_text", "Change requires text.".into()))?;
            let normalized = normalize_practice_text(kind, raw_text)
                .map_err(|e| ("learning.invalid_text", e.to_string()))?;
            Some(normalized)
        }
        "retire" => None,
        _ => None,
    };
    let label = if op == "retire" {
        None
    } else if op == "move_up" {
        if kind != LearningKind::Rule {
            return Err((
                "learning.invalid_kind",
                "move_up only supports rule learnings.".into(),
            ));
        }
        None
    } else {
        normalize_label(kind, &scope, obj.get("label").and_then(Value::as_str))
            .map_err(|e| ("learning.invalid_label", e.to_string()))?
    };
    let level = match obj.get("level") {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) => {
            let v = n
                .as_i64()
                .and_then(|v| i16::try_from(v).ok())
                .and_then(|v| AccessLevel::try_from(v).ok())
                .ok_or((
                    "learning.invalid_level",
                    "Invalid access level (0–9).".into(),
                ))?;
            Some(v)
        }
        _ => {
            return Err((
                "learning.invalid_level",
                "Invalid access level (0–9).".into(),
            ));
        }
    };
    let sources_arr = obj
        .get("sources")
        .and_then(Value::as_array)
        .filter(|a| op == "retire" || !a.is_empty())
        .ok_or((
            "learning.invalid_source",
            "Change must cite at least one source signal.".into(),
        ))?;
    let mut sources = Vec::with_capacity(sources_arr.len());
    for s in sources_arr {
        let id = s.as_str().and_then(|v| Uuid::parse_str(v).ok()).ok_or((
            "learning.invalid_source",
            "Invalid source signal UUID.".into(),
        ))?;
        if !sources.contains(&id) {
            sources.push(id);
        }
    }
    let rationale = obj
        .get("rationale")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    Ok(ParsedChange {
        op,
        scope,
        target,
        kind,
        text,
        label,
        level,
        sources,
        rationale,
    })
}

pub(super) fn parse_scope(value: Option<&Value>) -> Result<LearningScope, (&'static str, String)> {
    let obj = value
        .and_then(Value::as_object)
        .ok_or(("learning.invalid_scope", "Scope must be an object.".into()))?;
    let kind = obj
        .get("kind")
        .or_else(|| obj.get("scope"))
        .and_then(Value::as_str)
        .ok_or(("learning.invalid_scope", "Scope kind is required.".into()))?;
    match kind {
        "department" => {
            let id = obj
                .get("department_id")
                .and_then(Value::as_str)
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or(("learning.invalid_scope", "Invalid department_id.".into()))?;
            Ok(LearningScope::Department {
                department_id: DepartmentId::new(id),
            })
        }
        "desk" => {
            let id = obj
                .get("channel_id")
                .and_then(Value::as_str)
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or(("learning.invalid_scope", "Invalid channel_id.".into()))?;
            Ok(LearningScope::Desk { channel_id: id })
        }
        "step" => {
            let wf_id = obj
                .get("workflow_id")
                .and_then(Value::as_str)
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or(("learning.invalid_scope", "Invalid workflow_id.".into()))?;
            let step_key = obj
                .get("step_key")
                .and_then(Value::as_str)
                .ok_or(("learning.invalid_scope", "step_key is required.".into()))?;
            let normalized = normalize_step_key(step_key)
                .map_err(|e| ("learning.invalid_scope", e.to_string()))?;
            Ok(LearningScope::Step {
                workflow_id: WorkflowId::new(wf_id),
                step_key: normalized,
            })
        }
        _ => Err(("learning.invalid_scope", "Unknown scope kind.".into())),
    }
}

fn collect_referenced_workflows(changes: &[Value], folds: &[Value]) -> BTreeSet<WorkflowId> {
    let mut set = BTreeSet::new();
    for item in changes.iter().chain(folds.iter()) {
        if let Some(scope) = item.get("scope").and_then(Value::as_object)
            && scope
                .get("kind")
                .or_else(|| scope.get("scope"))
                .and_then(Value::as_str)
                == Some("step")
            && let Some(wf) = scope
                .get("workflow_id")
                .and_then(Value::as_str)
                .and_then(|s| Uuid::parse_str(s).ok())
        {
            set.insert(WorkflowId::new(wf));
        }
    }
    set
}

struct ParsedFold {
    scope: LearningScope,
    target: FoldTarget,
    instructions: String,
    absorbs: Vec<LearningId>,
    rationale: String,
}

fn parse_fold(raw: &Value) -> Result<ParsedFold, (&'static str, String)> {
    let obj = raw
        .as_object()
        .ok_or(("learning.invalid_fold", "Fold must be an object.".into()))?;
    let scope = parse_scope(obj.get("scope"))?;
    let target_obj = obj
        .get("target")
        .and_then(Value::as_object)
        .ok_or(("learning.invalid_fold", "Fold target is required.".into()))?;
    let target = match target_obj.get("kind").and_then(Value::as_str) {
        Some("existing") => {
            let skill_id = target_obj
                .get("skill_id")
                .and_then(Value::as_str)
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or(("learning.invalid_fold", "Invalid target skill_id.".into()))?;
            let expected_revision_id = target_obj
                .get("expected_revision_id")
                .and_then(Value::as_str)
                .and_then(|s| Uuid::parse_str(s).ok())
                .ok_or((
                    "learning.invalid_fold",
                    "Invalid expected_revision_id.".into(),
                ))?;
            FoldTarget::Existing {
                skill_id,
                expected_revision_id,
            }
        }
        Some("new") => {
            let raw_slug = target_obj.get("slug").and_then(Value::as_str).ok_or((
                "learning.invalid_fold",
                "New skill slug is required.".into(),
            ))?;
            let slug = SkillSlug::parse(raw_slug)
                .map_err(|e| ("learning.invalid_fold", e))?
                .as_str()
                .to_owned();
            let name = target_obj
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.chars().count() <= 120)
                .ok_or(("learning.invalid_fold", "Invalid new skill name.".into()))?
                .to_owned();
            let description = target_obj
                .get("description")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.chars().count() <= 500)
                .ok_or((
                    "learning.invalid_fold",
                    "Invalid new skill description.".into(),
                ))?
                .to_owned();
            FoldTarget::New {
                slug,
                name,
                description,
            }
        }
        _ => return Err(("learning.invalid_fold", "Invalid fold target kind.".into())),
    };
    let instructions = obj
        .get("instructions")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= limits::MAX_FOLD_INSTRUCTIONS_BYTES)
        .ok_or((
            "learning.invalid_fold",
            format!(
                "Fold instructions must be 1–{} bytes.",
                limits::MAX_FOLD_INSTRUCTIONS_BYTES
            ),
        ))?
        .to_owned();
    let absorbs_arr = obj
        .get("absorbs")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty() && a.len() <= limits::MAX_FOLD_ABSORBS)
        .ok_or((
            "learning.invalid_fold",
            "Fold must absorb 1–20 learnings.".into(),
        ))?;
    let mut absorbs = Vec::with_capacity(absorbs_arr.len());
    for v in absorbs_arr {
        let id = v.as_str().and_then(|s| Uuid::parse_str(s).ok()).ok_or((
            "learning.invalid_fold",
            "Invalid absorbed learning ID.".into(),
        ))?;
        let lid = LearningId::new(id);
        if !absorbs.contains(&lid) {
            absorbs.push(lid);
        }
    }
    let rationale = obj
        .get("rationale")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    Ok(ParsedFold {
        scope,
        target,
        instructions,
        absorbs,
        rationale,
    })
}

fn fold_target_to_json(target: &FoldTarget) -> Value {
    match target {
        FoldTarget::Existing {
            skill_id,
            expected_revision_id,
        } => json!({
            "kind": "existing",
            "skill_id": skill_id.to_string(),
            "expected_revision_id": expected_revision_id.to_string(),
        }),
        FoldTarget::New {
            slug,
            name,
            description,
        } => json!({
            "kind": "new",
            "slug": slug,
            "name": name,
            "description": description,
        }),
    }
}

fn validate_fold_scope_ownership(
    scope: &LearningScope,
    dept_id: DepartmentId,
    locked: &LockedScopes,
) -> Result<(), (&'static str, String)> {
    match scope {
        LearningScope::Department { department_id } => {
            if *department_id == dept_id {
                Ok(())
            } else {
                Err((
                    "learning.invalid_scope",
                    "Fold targets a different department.".into(),
                ))
            }
        }
        LearningScope::Desk { channel_id } => {
            if locked.dept_desks.contains_key(channel_id) {
                Ok(())
            } else {
                Err((
                    "learning.invalid_scope",
                    "Desk does not belong to this department.".into(),
                ))
            }
        }
        LearningScope::Step { workflow_id, .. } => {
            let has_dept_binding = locked
                .workflow_bindings
                .get(workflow_id)
                .is_some_and(|list| list.iter().any(|(_, d, _)| *d == dept_id));
            if has_dept_binding {
                Ok(())
            } else {
                Err((
                    "learning.invalid_scope",
                    "Workflow has no active binding on a desk of this department.".into(),
                ))
            }
        }
    }
}

fn validate_scope_ownership(
    parsed: &ParsedChange,
    dept_id: DepartmentId,
    locked: &LockedScopes,
) -> Result<(), (&'static str, String)> {
    if parsed.op == "move_up" {
        return match parsed.scope {
            LearningScope::Department { department_id } if department_id == dept_id => Ok(()),
            _ => Err((
                "learning.invalid_scope",
                "move_up must target this department's scope.".into(),
            )),
        };
    }
    match &parsed.scope {
        LearningScope::Department { department_id } => {
            if *department_id == dept_id {
                Ok(())
            } else {
                Err((
                    "learning.invalid_scope",
                    "Change targets a different department.".into(),
                ))
            }
        }
        LearningScope::Desk { channel_id } => {
            if locked.dept_desks.contains_key(channel_id) {
                Ok(())
            } else {
                Err((
                    "learning.invalid_scope",
                    "Desk does not belong to this department.".into(),
                ))
            }
        }
        LearningScope::Step { workflow_id, .. } => {
            let has_dept_binding = locked
                .workflow_bindings
                .get(workflow_id)
                .is_some_and(|list| list.iter().any(|(_, d, _)| *d == dept_id));
            if has_dept_binding {
                Ok(())
            } else {
                Err((
                    "learning.invalid_scope",
                    "Workflow has no active binding on a desk of this department.".into(),
                ))
            }
        }
    }
}

fn scope_is_auto(scope: &LearningScope, dept_id: DepartmentId, locked: &LockedScopes) -> bool {
    match scope {
        LearningScope::Department { department_id } => {
            *department_id == dept_id && locked.dept_mode == LearningMode::Auto
        }
        LearningScope::Desk { channel_id } => locked
            .dept_desks
            .get(channel_id)
            .is_some_and(|(_, mode)| *mode == LearningMode::Auto),
        LearningScope::Step { workflow_id, .. } => {
            let Some(bindings) = locked.workflow_bindings.get(workflow_id) else {
                return false;
            };
            !bindings.is_empty()
                && bindings.iter().any(|(_, d, _)| *d == dept_id)
                && bindings
                    .iter()
                    .all(|(_, _, mode)| *mode == LearningMode::Auto)
        }
    }
}

fn scope_display_label(
    scope: &LearningScope,
    dept_id: DepartmentId,
    dept_name: &str,
    locked: &LockedScopes,
) -> String {
    match scope {
        LearningScope::Department { department_id } if *department_id == dept_id => {
            format!("Department: {dept_name}")
        }
        LearningScope::Department { department_id } => {
            format!("Department {}", department_id.as_uuid())
        }
        LearningScope::Desk { channel_id } => match locked.dept_desks.get(channel_id) {
            Some((name, _)) => format!("Desk: {name}"),
            None => format!("Desk {channel_id}"),
        },
        LearningScope::Step { step_key, .. } => format!("Step: {step_key}"),
    }
}

async fn writer_manages_scope_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    writer: &LearningWriter,
    dept_id: DepartmentId,
    scope: &LearningScope,
) -> Result<bool, LearningStepError> {
    let target = match scope {
        LearningScope::Department { department_id } => ManagementTarget::Unit(*department_id),
        LearningScope::Desk { .. } => ManagementTarget::Unit(dept_id),
        LearningScope::Step { workflow_id, .. } => ManagementTarget::Definition(*workflow_id),
    };
    Ok(writer.manages_on(tx, company, target).await?)
}

struct ActiveTarget {
    kind: LearningKind,
    text: String,
    access_level: AccessLevel,
}

async fn load_active_target_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    target_id: Uuid,
    scope: &LearningScope,
) -> Result<Option<ActiveTarget>, LearningStepError> {
    #[derive(sqlx::FromRow)]
    struct Row {
        scope: String,
        department_id: Option<Uuid>,
        channel_id: Option<Uuid>,
        workflow_id: Option<Uuid>,
        step_key: Option<String>,
        kind: String,
        text: String,
        access_level: i16,
    }
    let row: Option<Row> = sqlx::query_as(
        "SELECT scope, department_id, channel_id, workflow_id, step_key, kind, text, \
                access_level::smallint AS access_level \
           FROM learnings \
          WHERE company_id = $1 AND id = $2 AND state = 'active' \
          FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(target_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let matches = match scope {
        LearningScope::Department { department_id } => {
            row.scope == "department" && row.department_id == Some(department_id.as_uuid())
        }
        LearningScope::Desk { channel_id } => {
            row.scope == "desk" && row.channel_id == Some(*channel_id)
        }
        LearningScope::Step {
            workflow_id,
            step_key,
        } => {
            row.scope == "step"
                && row.workflow_id == Some(workflow_id.as_uuid())
                && row.step_key.as_deref() == Some(step_key.as_str())
        }
    };
    if !matches {
        return Ok(None);
    }
    let kind = LearningKind::parse(&row.kind).ok_or(LearningStepError::InvalidInput)?;
    let access_level =
        AccessLevel::try_from(row.access_level).map_err(|_| LearningStepError::InvalidInput)?;
    Ok(Some(ActiveTarget {
        kind,
        text: row.text,
        access_level,
    }))
}

async fn check_add_cap_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    scope: &LearningScope,
    kind: LearningKind,
) -> Result<Option<(&'static str, String)>, LearningStepError> {
    match scope {
        LearningScope::Department { department_id } => {
            let direct: i64 = sqlx::query_scalar(
                "SELECT COUNT(*)::bigint FROM learnings \
                  WHERE company_id = $1 AND scope = 'department' \
                    AND department_id = $2 AND state = 'active'",
            )
            .bind(company.as_uuid())
            .bind(department_id.as_uuid())
            .fetch_one(&mut **tx)
            .await?;
            if direct as usize >= limits::MAX_DEPARTMENT_RULES {
                return Ok(Some((
                    CAP_REACHED_CODE,
                    format!(
                        "Department already has {} active rules.",
                        limits::MAX_DEPARTMENT_RULES
                    ),
                )));
            }
            let parent_id: Option<Uuid> = sqlx::query_scalar(
                "SELECT parent_id FROM departments WHERE company_id = $1 AND id = $2",
            )
            .bind(company.as_uuid())
            .bind(department_id.as_uuid())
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
            .bind(department_id.as_uuid())
            .bind(MAX_DEPARTMENT_DEPTH as i32)
            .fetch_one(&mut **tx)
            .await?;
            if (above + heaviest + 1) as usize > limits::MAX_DEPARTMENT_CHAIN_RULES {
                return Ok(Some((
                    CHAIN_CAP_REACHED_CODE,
                    format!(
                        "Adding this rule would exceed the {}-rule department chain cap.",
                        limits::MAX_DEPARTMENT_CHAIN_RULES
                    ),
                )));
            }
            Ok(None)
        }
        LearningScope::Desk { channel_id } => {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*)::bigint FROM learnings \
                  WHERE company_id = $1 AND scope = 'desk' \
                    AND channel_id = $2 AND state = 'active'",
            )
            .bind(company.as_uuid())
            .bind(channel_id)
            .fetch_one(&mut **tx)
            .await?;
            if count as usize >= limits::MAX_DESK_RULES {
                return Ok(Some((
                    CAP_REACHED_CODE,
                    format!("Desk already has {} active rules.", limits::MAX_DESK_RULES),
                )));
            }
            Ok(None)
        }
        LearningScope::Step {
            workflow_id,
            step_key,
        } => {
            let count: i64 = sqlx::query_scalar(
                "SELECT COUNT(*)::bigint FROM learnings \
                  WHERE company_id = $1 AND scope = 'step' \
                    AND workflow_id = $2 AND step_key = $3 \
                    AND kind = $4 AND state = 'active'",
            )
            .bind(company.as_uuid())
            .bind(workflow_id.as_uuid())
            .bind(step_key)
            .bind(kind.as_str())
            .fetch_one(&mut **tx)
            .await?;
            let cap = match kind {
                LearningKind::Rule => limits::MAX_STEP_RULES,
                LearningKind::Example => limits::MAX_STEP_EXAMPLES,
            };
            if count as usize >= cap {
                return Ok(Some((
                    CAP_REACHED_CODE,
                    format!("Step already has {cap} active {}s.", kind.as_str()),
                )));
            }
            Ok(None)
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn insert_learning_from_pass_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    scope: &LearningScope,
    kind: LearningKind,
    text: &str,
    label: Option<&str>,
    access_level: AccessLevel,
    origin: &'static str,
    decision_id: Option<Uuid>,
    pass_run_id: Option<Uuid>,
    created_by: &Value,
    replaces_id: Option<Uuid>,
) -> Result<Uuid, LearningStepError> {
    let id = Uuid::new_v4();
    let (dept_id, channel_id, workflow_id, step_key) = match scope {
        LearningScope::Department { department_id } => {
            (Some(department_id.as_uuid()), None, None, None)
        }
        LearningScope::Desk { channel_id } => (None, Some(*channel_id), None, None),
        LearningScope::Step {
            workflow_id,
            step_key,
        } => (
            None,
            None,
            Some(workflow_id.as_uuid()),
            Some(step_key.as_str()),
        ),
    };
    sqlx::query(
        "INSERT INTO learnings \
            (id, company_id, scope, department_id, channel_id, workflow_id, step_key, \
             kind, text, label, access_level, origin, decision_id, pass_run_id, \
             created_by, state, replaces_id) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11::smallint, $12, $13, $14, $15, 'active', $16)",
    )
    .bind(id)
    .bind(company.as_uuid())
    .bind(scope.kind_str())
    .bind(dept_id)
    .bind(channel_id)
    .bind(workflow_id)
    .bind(step_key)
    .bind(kind.as_str())
    .bind(text)
    .bind(label)
    .bind(access_level.as_i16())
    .bind(origin)
    .bind(decision_id)
    .bind(pass_run_id)
    .bind(created_by)
    .bind(replaces_id)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

async fn retire_active_learning_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    learning_id: Uuid,
    retired_by: &Value,
    reason: LearningRetireReason,
    retired_pass_run: Option<Uuid>,
) -> Result<bool, LearningStepError> {
    let updated = sqlx::query(
        "UPDATE learnings \
            SET state = 'retired', \
                retired_at = clock_timestamp(), \
                retired_by = $3, \
                retired_reason = $4, retired_pass_run_id = $5 \
          WHERE company_id = $1 AND id = $2 AND state = 'active'",
    )
    .bind(company.as_uuid())
    .bind(learning_id)
    .bind(retired_by)
    .bind(reason.as_str())
    .bind(retired_pass_run)
    .execute(&mut **tx)
    .await?;
    Ok(updated.rows_affected() == 1)
}

async fn insert_learning_sources_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    pass: RunId,
    learning_id: Uuid,
    sources: &[Uuid],
) -> Result<(), LearningStepError> {
    if sources.is_empty() {
        return Ok(());
    }
    let expected: BTreeSet<_> = sources.iter().copied().collect();
    let inserted: Vec<Uuid> = sqlx::query_scalar(
        "INSERT INTO learning_sources \
             (company_id, learning_id, signal_id, channel_id, kind, external, access_level, author, captured_at) \
         SELECT signal.company_id, $2, signal.id, signal.channel_id, signal.kind, \
                signal.external, signal.access_level, signal.author, signal.created_at \
           FROM learning_signals AS signal \
          WHERE signal.company_id = $1 AND signal.id = ANY($3) \
            AND signal.pass_run_id = $4 AND signal.state = 'claimed' \
         RETURNING signal_id",
    )
    .bind(company.as_uuid())
    .bind(learning_id)
    .bind(sources)
    .bind(pass.as_uuid())
    .fetch_all(&mut **tx)
    .await?;
    if inserted.into_iter().collect::<BTreeSet<_>>() != expected {
        return Err(LearningStepError::InvalidInput);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert_parent_suggestion_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    parent_id: DepartmentId,
    pass_desk_id: Uuid,
    pass_run_id: Uuid,
    text: &str,
    reason: &str,
    external: bool,
    content_exact: bool,
    access_level: AccessLevel,
) -> Result<Option<Uuid>, LearningStepError> {
    // Advisory lock for `parent_id` was acquired before locking `departments`.
    if !super::super::learning_signals::reserve_pending_on(
        tx,
        company,
        parent_id.as_uuid(),
        external,
    )
    .await?
    {
        return Ok(None);
    }
    let id = Uuid::new_v4();
    let author_json = serde_json::to_value(LearningSignalAuthor::system()).map_err(|e| {
        LearningStepError::Storage(crate::app_error::AppError::Internal(e.to_string()))
    })?;
    sqlx::query(
        "INSERT INTO learning_signals \
            (company_id, id, department_id, channel_id, run_id, workflow_id, step_key, \
             kind, decision_id, text, reason, scope_hint, expected_label, author, \
             external, access_level, state, content_exact) \
         VALUES ($1, $2, $3, $4, $5, NULL, NULL, 'suggestion', NULL, $6, $7, 'department', \
                 NULL, $8, $9, $10::smallint, 'pending', $11)",
    )
    .bind(company.as_uuid())
    .bind(id)
    .bind(parent_id.as_uuid())
    .bind(pass_desk_id)
    .bind(pass_run_id)
    .bind(text)
    .bind(reason)
    .bind(author_json)
    .bind(external)
    .bind(access_level.as_i16())
    .bind(content_exact)
    .execute(&mut **tx)
    .await?;
    Ok(Some(id))
}

pub(super) fn scope_to_json(scope: &LearningScope) -> Value {
    match scope {
        LearningScope::Department { department_id } => json!({
            "kind": "department",
            "department_id": department_id.as_uuid().to_string(),
        }),
        LearningScope::Desk { channel_id } => json!({
            "kind": "desk",
            "channel_id": channel_id.to_string(),
        }),
        LearningScope::Step {
            workflow_id,
            step_key,
        } => json!({
            "kind": "step",
            "workflow_id": workflow_id.as_uuid().to_string(),
            "step_key": step_key,
        }),
    }
}

fn build_review_item(
    parsed: &ParsedChange,
    effective_level: AccessLevel,
    current_text: Option<&str>,
    scope_label: &str,
    external: bool,
    max_source_level: AccessLevel,
) -> Value {
    let sources: Vec<Value> = parsed
        .sources
        .iter()
        .map(|s| json!(s.to_string()))
        .collect();
    json!({
        "op": parsed.op,
        "scope": scope_to_json(&parsed.scope),
        "scope_label": scope_label,
        "target": parsed.target.map(|id| id.to_string()),
        "kind": parsed.kind.as_str(),
        "current_text": current_text,
        "text": parsed.text,
        "label": parsed.label,
        "level": effective_level.as_i16(),
        "sources": sources,
        "external": external,
        "max_source_level": max_source_level.as_i16(),
        "rationale": parsed.rationale,
        "keep": true,
    })
}

fn push_refused(out: &mut Vec<Value>, index: usize, code: &'static str, message: &str) {
    out.push(json!({
        "index": index,
        "code": code,
        "message": message,
    }));
}

fn truncate_chars_trimmed(input: &str, max_chars: usize) -> String {
    let trimmed = input.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    trimmed
        .chars()
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_owned()
}
