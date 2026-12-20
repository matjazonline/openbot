//! Viewer-gated projection of a `learning_review` human decision (`plan/.archive/feedback-learning/03`
//! Batch B #4).
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::adapters::persistence::workflow::{association, authority};
use crate::adapters::persistence::{PostgresPersistence, administration};
use crate::app_error::{AppError, AppResult};
use crate::application::{
    learning::limits,
    ports::administration::ManagementTarget,
    workflow::{
        RelatedAssociation, RelatedChannelId, WorkflowActor,
        decisions::{DecisionId, DecisionView},
        learning_steps::{
            LearningReviewFold, LearningReviewItem, LearningReviewNote, LearningReviewSource,
            LearningReviewView, LearningScopeChoice,
        },
        registry::ModelStep,
    },
};
use crate::domain::{
    entities::access_level::AccessLevel,
    workflow::{CompanyId, WorkflowId},
};

pub(crate) async fn load_learning_review(
    persistence: &PostgresPersistence,
    company: CompanyId,
    viewer: WorkflowActor,
    decision: DecisionId,
) -> AppResult<Option<LearningReviewView>> {
    let mut tx = persistence.pool().begin().await?;
    let view = load_learning_review_on(&mut tx, company, viewer, decision).await?;
    tx.rollback().await?;
    Ok(view)
}

async fn load_learning_review_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    viewer: WorkflowActor,
    decision: DecisionId,
) -> AppResult<Option<LearningReviewView>> {
    let viewer_level = authority::authorize_person_read_on(tx, company, viewer).await?;

    let row: Option<(Uuid, String, Option<Value>)> = sqlx::query_as(
        "SELECT decision.run_id, \
                decision.subject_kind, \
                execution.frozen_inputs->'proposal' AS proposal \
           FROM workflow_decisions AS decision \
           JOIN workflow_executions AS execution \
             ON execution.company_id = decision.company_id \
            AND execution.run_id = decision.run_id \
            AND execution.id = decision.execution_id \
          WHERE decision.company_id = $1 AND decision.id = $2",
    )
    .bind(company.as_uuid())
    .bind(decision.0)
    .fetch_optional(&mut **tx)
    .await?;

    let Some((pass_run_id, subject_kind, Some(proposal))) = row else {
        return Ok(None);
    };
    if subject_kind != "business"
        || proposal.get("kind").and_then(Value::as_str) != Some("learning_review")
    {
        return Ok(None);
    }

    let dept_id = proposal
        .get("department_id")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok());
    let department_name = proposal
        .get("department_name")
        .and_then(Value::as_str)
        .unwrap_or("Department")
        .to_owned();

    let scope_choices = if let Some(dept_id) = dept_id {
        load_scope_choices_on(tx, company, dept_id, &department_name).await?
    } else {
        Vec::new()
    };

    let raw_notes = proposal
        .get("notes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut notes = Vec::with_capacity(raw_notes.len());
    for (note_idx, raw_note) in raw_notes.iter().enumerate() {
        let (text, workflow_id, step_key) = match raw_note {
            Value::String(s) => (s.clone(), None, None),
            Value::Object(obj) => {
                let Some(text) = obj.get("text").and_then(Value::as_str) else {
                    continue;
                };
                let wf = obj
                    .get("workflow_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let sk = obj
                    .get("step_key")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                (text.to_owned(), wf, sk)
            }
            _ => continue,
        };
        let open_draft_href = if let Some(wf_str) = workflow_id.as_deref()
            && let Ok(wf_uuid) = Uuid::parse_str(wf_str)
        {
            let manages = administration::management_role_on(
                tx,
                viewer.user_id(),
                company,
                ManagementTarget::Definition(WorkflowId::new(wf_uuid)),
            )
            .await?
            .is_some();
            if manages {
                Some(format!(
                    "/ui/workflows?company_id={}&workflow_id={wf_uuid}&tab=editor&note_decision_id={}&note_index={note_idx}",
                    company.as_uuid(),
                    decision.0
                ))
            } else {
                None
            }
        } else {
            None
        };
        notes.push(LearningReviewNote {
            index: note_idx,
            text,
            workflow_id,
            step_key,
            open_draft_href,
        });
    }

    let raw_items = proposal
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let targets: Vec<_> = raw_items.iter().filter_map(effectiveness_target).collect();
    let effectiveness = load_effectiveness_on(tx, company, viewer, pass_run_id, &targets).await?;

    let mut items = Vec::with_capacity(raw_items.len());
    for (index, item) in raw_items.iter().enumerate() {
        let op = item
            .get("op")
            .and_then(Value::as_str)
            .unwrap_or("add")
            .to_owned();
        let kind = item
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("rule")
            .to_owned();
        let scope_val = item.get("scope").cloned().unwrap_or(Value::Null);
        let scope_value = encode_scope_value(&scope_val);
        let scope_label = item
            .get("scope_label")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| {
                scope_choices
                    .iter()
                    .find(|c| c.value == scope_value)
                    .map(|c| c.label.clone())
            })
            .unwrap_or_else(|| scope_value.clone());
        let target = item
            .get("target")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let current_text = if matches!(op.as_str(), "edit" | "retire") {
            if let Some(tid) = target.as_deref().and_then(|s| Uuid::parse_str(s).ok()) {
                let live: Option<(String, i16)> = sqlx::query_as(
                    "SELECT text, access_level::smallint FROM learnings \
                      WHERE company_id = $1 AND id = $2",
                )
                .bind(company.as_uuid())
                .bind(tid)
                .fetch_optional(&mut **tx)
                .await?;
                match live {
                    Some((text, lvl))
                        if viewer_level.membership.is_owner()
                            || AccessLevel::try_from(lvl)
                                .is_ok_and(|l| viewer_level.access_level >= l) =>
                    {
                        Some(text)
                    }
                    Some(_) => Some("[Restricted learning]".into()),
                    None => item
                        .get("current_text")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                }
            } else {
                item.get("current_text")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            }
        } else {
            None
        };
        let text = item
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let label = item.get("label").and_then(Value::as_str).map(str::to_owned);
        let level = item
            .get("level")
            .and_then(Value::as_i64)
            .and_then(|v| i16::try_from(v).ok())
            .unwrap_or(0);
        let max_source_level = item
            .get("max_source_level")
            .and_then(Value::as_i64)
            .and_then(|v| i16::try_from(v).ok())
            .unwrap_or(0);
        let external = item
            .get("external")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let rationale = item
            .get("rationale")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let reason = item
            .get("reason")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let source_ids: Vec<String> = item
            .get("sources")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        let mut sources = Vec::with_capacity(source_ids.len());
        for raw_sid in &source_ids {
            let resolved = if let Ok(sid) = Uuid::parse_str(raw_sid) {
                resolve_source_visibility_on(tx, company, viewer, viewer_level, sid).await?
            } else {
                LearningReviewSource::Restricted
            };
            sources.push(resolved);
        }

        let evidence = effectiveness_target(item).and_then(|id| effectiveness.get(&id));

        items.push(LearningReviewItem {
            index,
            scope_editable: op == "add",
            op,
            kind,
            scope_value,
            scope_label,
            target,
            current_text,
            text,
            label,
            level,
            max_source_level,
            external,
            content_exact: item
                .get("content_exact")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            rationale,
            reason,
            sources,
            runs_with: evidence.and_then(|sample| sample.runs_with),
            runs_with_feedback: evidence.and_then(|sample| sample.runs_with_feedback),
            idle: evidence.is_some_and(|sample| sample.idle),
        });
    }

    // Project proposed folds (`05` Batch B #3).
    let raw_folds = proposal
        .get("folds")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut folds = Vec::with_capacity(raw_folds.len());
    for (index, fold) in raw_folds.iter().enumerate() {
        let scope_val = fold.get("scope").cloned().unwrap_or(Value::Null);
        let scope_value = encode_scope_value(&scope_val);
        // Lookups below are bound to the fold's own scope (`FBL-P05-B1-F3`): anything outside it
        // shows as unavailable rather than its text.
        let fold_scope = super::apply::parse_scope(Some(&scope_val)).ok();
        let scope_label = fold
            .get("scope_label")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| {
                scope_choices
                    .iter()
                    .find(|c| c.value == scope_value)
                    .map(|c| c.label.clone())
            })
            .unwrap_or_else(|| scope_value.clone());
        let target_obj = fold.get("target").and_then(Value::as_object);
        let target_kind = target_obj
            .and_then(|t| t.get("kind"))
            .and_then(Value::as_str)
            .unwrap_or("existing")
            .to_owned();
        let skill_id = target_obj
            .and_then(|t| t.get("skill_id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let expected_revision_id = target_obj
            .and_then(|t| t.get("expected_revision_id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let skill_slug = target_obj
            .and_then(|t| t.get("slug"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let skill_description = target_obj
            .and_then(|t| t.get("description"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let skill_name = fold
            .get("skill_name")
            .and_then(Value::as_str)
            .or_else(|| {
                target_obj
                    .and_then(|t| t.get("name"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("Skill")
            .to_owned();
        let target_skill = skill_id.as_deref().and_then(|s| Uuid::parse_str(s).ok());
        let required_access_level = fold
            .get("required_access_level")
            .and_then(Value::as_i64)
            .and_then(|level| i16::try_from(level).ok())
            .unwrap_or(0);
        if !viewer_level.membership.is_owner()
            && viewer_level.access_level.as_i16() < required_access_level
        {
            return Ok(None);
        }
        let target_in_scope = match (target_kind.as_str(), &fold_scope, dept_id, target_skill) {
            ("existing", Some(fold_scope), Some(dept), Some(skill)) => {
                super::fold_target_in_scope_on(tx, company, dept, fold_scope, skill).await?
            }
            _ => false,
        };
        let current_instructions = match (
            target_in_scope,
            target_skill,
            expected_revision_id
                .as_deref()
                .and_then(|s| Uuid::parse_str(s).ok()),
        ) {
            (true, Some(skill), Some(rev_id)) => sqlx::query_scalar::<_, String>(
                "SELECT instructions FROM skill_revisions \
                  WHERE company_id = $1 AND id = $2 AND skill_id = $3
                    AND access_level <= public.skill_reader_level($4, $1)",
            )
            .bind(company.as_uuid())
            .bind(rev_id)
            .bind(skill)
            .bind(viewer.user_id())
            .fetch_optional(&mut **tx)
            .await?
            .or_else(|| {
                fold.get("current_instructions")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            }),
            _ => None,
        };
        let (attachments, hidden_attachments) = match target_skill.filter(|_| target_in_scope) {
            Some(skill) => {
                crate::adapters::persistence::skill::revisions::layer_uses_on(
                    tx,
                    viewer.user_id(),
                    company.as_uuid(),
                    skill,
                )
                .await?
            }
            None => (Vec::new(), 0),
        };
        let instructions = fold
            .get("instructions")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let rationale = fold
            .get("rationale")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let absorbs: Vec<String> = fold
            .get("absorbs")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let mut absorbed_summaries = Vec::with_capacity(absorbs.len());
        let mut max_absorbed_level: i16 = fold
            .get("max_absorbed_level")
            .and_then(Value::as_i64)
            .and_then(|v| i16::try_from(v).ok())
            .unwrap_or(0);
        let absorb_ids: Vec<Uuid> = absorbs
            .iter()
            .filter_map(|raw| Uuid::parse_str(raw).ok())
            .collect();
        let absorbs_in_scope = match &fold_scope {
            Some(fold_scope) => {
                super::learnings_in_scope_on(tx, company, fold_scope, &absorb_ids).await?
            }
            None => BTreeSet::new(),
        };
        for raw_id in &absorbs {
            if let Ok(lid) = Uuid::parse_str(raw_id) {
                if !absorbs_in_scope.contains(&lid) {
                    absorbed_summaries.push("[Unavailable learning]".into());
                    continue;
                }
                let row: Option<(String, i16)> = sqlx::query_as(
                    "SELECT text, access_level::smallint FROM learnings \
                      WHERE company_id = $1 AND id = $2",
                )
                .bind(company.as_uuid())
                .bind(lid)
                .fetch_optional(&mut **tx)
                .await?;
                match row {
                    Some((text, lvl)) => {
                        if lvl > max_absorbed_level {
                            max_absorbed_level = lvl;
                        }
                        if viewer_level.membership.is_owner()
                            || AccessLevel::try_from(lvl)
                                .is_ok_and(|l| viewer_level.access_level >= l)
                        {
                            absorbed_summaries.push(text);
                        } else {
                            absorbed_summaries.push("[Restricted learning]".into());
                        }
                    }
                    None => absorbed_summaries.push("[Unavailable learning]".into()),
                }
            }
        }
        folds.push(LearningReviewFold {
            index,
            scope_value,
            scope_label,
            target_kind,
            skill_id,
            expected_revision_id,
            skill_slug,
            skill_name,
            skill_description,
            current_instructions,
            instructions,
            absorbs,
            absorbed_summaries,
            max_absorbed_level,
            required_access_level,
            attachments,
            hidden_attachments,
            rationale,
        });
    }

    let dismissal_ids: Vec<Uuid> = proposal
        .get("dismissals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|id| id.as_str().and_then(|raw| Uuid::parse_str(raw).ok()))
        .collect();
    let mut dismissals = Vec::new();
    for signal in dismissal_ids {
        let visibility =
            resolve_source_visibility_on(tx, company, viewer, viewer_level, signal).await?;
        let text = if matches!(visibility, LearningReviewSource::Linked { .. }) {
            sqlx::query_scalar(
                "SELECT text FROM learning_signals WHERE company_id = $1 AND pass_run_id = $2 AND id = $3",
            )
            .bind(company.as_uuid())
            .bind(pass_run_id)
            .bind(signal)
            .fetch_optional(&mut **tx)
            .await?
        } else {
            None
        };
        dismissals.push(text.unwrap_or_else(|| "Restricted feedback".into()));
    }
    let refusals = sqlx::query_scalar(
        "SELECT message FROM learning_step_receipts AS receipt \
          JOIN workflow_executions AS execution ON execution.company_id = receipt.company_id \
           AND execution.run_id = receipt.run_id AND execution.id = receipt.execution_id \
          CROSS JOIN LATERAL ( \
              SELECT item.value->>'message' AS message FROM jsonb_array_elements( \
                  (receipt.output->'refused') || (receipt.output->'refused_folds')) AS item(value) \
              UNION ALL SELECT receipt.output->>'dismissal_refusal' \
          ) AS refusal \
         WHERE receipt.company_id = $1 AND receipt.run_id = $2 \
           AND receipt.step_kind = 'learning.apply' AND execution.frozen_inputs ? 'approval_step' \
           AND refusal.message IS NOT NULL",
    )
    .bind(company.as_uuid())
    .bind(pass_run_id)
    .fetch_all(&mut **tx)
    .await?;

    Ok(Some(LearningReviewView {
        dismissals,
        refusals,
        department_name,
        items,
        folds,
        notes,
        scope_choices,
    }))
}

fn effectiveness_target(item: &Value) -> Option<Uuid> {
    match item.get("op")?.as_str()? {
        "edit" | "retire" => Uuid::parse_str(item.get("target")?.as_str()?).ok(),
        _ => None,
    }
}

#[derive(sqlx::FromRow)]
struct Effectiveness {
    id: Uuid,
    runs_with: Option<i64>,
    runs_with_feedback: Option<i64>,
    idle: bool,
}

async fn load_effectiveness_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    viewer: WorkflowActor,
    pass_run_id: Uuid,
    targets: &[Uuid],
) -> AppResult<BTreeMap<Uuid, Effectiveness>> {
    if targets.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<Effectiveness> = sqlx::query_as(include_str!("review_effectiveness.sql"))
        .bind(company.as_uuid())
        .bind(pass_run_id)
        .bind(viewer.user_id())
        .bind(targets)
        .bind(limits::EFFECTIVENESS_WINDOW_DAYS as i32)
        .bind(limits::IDLE_LEARNING_DAYS as i32)
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows.into_iter().map(|row| (row.id, row)).collect())
}

fn source_arrays(document: &mut Value) -> impl Iterator<Item = &mut Value> {
    let (mut dismissals, mut items) = (None, None);
    if let Some(fields) = document.as_object_mut() {
        for (key, value) in fields {
            match key.as_str() {
                "dismissals" => dismissals = Some(value),
                "items" => items = value.as_array_mut(),
                _ => {}
            }
        }
    }
    dismissals.into_iter().chain(
        items
            .into_iter()
            .flatten()
            .filter_map(|item| item.get_mut("sources")),
    )
}

pub(in crate::adapters::persistence::workflow) async fn mask_source_ids_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    viewer: WorkflowActor,
    view: &mut DecisionView,
) -> AppResult<()> {
    let mut arrays: Vec<_> = source_arrays(&mut view.proposal).collect();
    if let Some(submission) = &mut view.submission {
        arrays.extend(source_arrays(&mut submission.data));
    }
    let ids: BTreeSet<Uuid> = arrays
        .iter()
        .filter_map(|array| array.as_array())
        .flatten()
        .filter_map(|id| id.as_str()?.parse().ok())
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let visible: Vec<Uuid> = sqlx::query_scalar(
        "SELECT signal.id FROM learning_signals AS signal
           JOIN principals AS person ON person.company_id = signal.company_id
              AND person.kind = 'person' AND person.user_id = $3
           JOIN LATERAL public.membership_of($3, signal.company_id) AS member ON true
          WHERE signal.company_id = $1 AND signal.id = ANY($2)
            AND (member.role = 'owner' OR member.access_level >= signal.access_level)
            AND public.notification_principal_can_view($1, signal.channel_id, person.id)",
    )
    .bind(company.as_uuid())
    .bind(ids.into_iter().collect::<Vec<_>>())
    .bind(viewer.user_id())
    .fetch_all(&mut **tx)
    .await?;
    let visible: BTreeSet<_> = visible.into_iter().collect();
    for array in arrays.into_iter().filter_map(Value::as_array_mut) {
        array.retain(|id| {
            id.as_str()
                .and_then(|id| id.parse::<Uuid>().ok())
                .is_some_and(|id| visible.contains(&id))
        });
    }
    Ok(())
}

async fn resolve_source_visibility_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    viewer: WorkflowActor,
    viewer_level: crate::domain::entities::access_level::LevelActor,
    signal_id: Uuid,
) -> AppResult<LearningReviewSource> {
    #[derive(sqlx::FromRow)]
    struct SigRow {
        channel_id: Uuid,
        run_id: Uuid,
        decision_id: Option<Uuid>,
        kind: String,
        access_level: i16,
    }
    let Some(sig) = sqlx::query_as::<_, SigRow>(
        "SELECT channel_id, run_id, decision_id, kind, access_level::smallint AS access_level \
           FROM learning_signals \
          WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(signal_id)
    .fetch_optional(&mut **tx)
    .await?
    else {
        return Ok(LearningReviewSource::Restricted);
    };

    let Ok(sig_level) = AccessLevel::try_from(sig.access_level) else {
        return Ok(LearningReviewSource::Restricted);
    };
    if !viewer_level.membership.is_owner() && viewer_level.access_level < sig_level {
        return Ok(LearningReviewSource::Restricted);
    }
    // Only a denial restricts the source; any other failure propagates (`src/AGENTS.md`).
    match association::authorize_association(
        tx,
        company,
        viewer,
        RelatedAssociation::Channel(RelatedChannelId::new(sig.channel_id)),
    )
    .await
    {
        Ok(_) => {}
        Err(AppError::NotFound(_) | AppError::Forbidden(_)) => {
            return Ok(LearningReviewSource::Restricted);
        }
        Err(error) => return Err(error),
    }

    let run_visible: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM workflow_runs AS run
            JOIN principals AS person ON person.company_id = run.company_id
              AND person.kind = 'person' AND person.user_id = $3
            JOIN LATERAL public.membership_of($3, run.company_id) AS member ON true
            WHERE run.company_id = $1 AND run.id = $2
              AND (member.role = 'owner' OR member.access_level >= run.content_level)
              AND public.workflow_run_person_can_view($1, run.id, person.id)
        )",
    )
    .bind(company.as_uuid())
    .bind(sig.run_id)
    .bind(viewer.user_id())
    .fetch_one(&mut **tx)
    .await?;
    if !run_visible {
        return Ok(LearningReviewSource::Restricted);
    }

    if let Some(did) = sig.decision_id {
        return Ok(LearningReviewSource::Linked {
            label: format!("Decision ({})", sig.kind.replace('_', " ")),
            href: format!("/ui/workflow-decisions/{did}"),
        });
    }
    // Run pages are company-admin only (`trail` learning 2026-12-09).
    if viewer_level.membership.administers_company() {
        return Ok(LearningReviewSource::Linked {
            label: format!("Run ({})", sig.kind.replace('_', " ")),
            href: format!(
                "/ui/workflow-runs?company_id={}&run_id={}",
                company.as_uuid(),
                sig.run_id
            ),
        });
    }
    Ok(LearningReviewSource::Restricted)
}

async fn load_scope_choices_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    dept_id: Uuid,
    dept_name: &str,
) -> AppResult<Vec<LearningScopeChoice>> {
    let mut choices = vec![LearningScopeChoice {
        value: format!("dept:{dept_id}"),
        label: format!("Department: {dept_name}"),
        is_step: false,
    }];
    let desks: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, name FROM channels \
          WHERE company_id = $1 AND department_id = $2 AND kind = 'desk' \
          ORDER BY lower(name) ASC, id ASC",
    )
    .bind(company.as_uuid())
    .bind(dept_id)
    .fetch_all(&mut **tx)
    .await?;
    for (cid, name) in &desks {
        choices.push(LearningScopeChoice {
            value: format!("desk:{cid}"),
            label: format!("Desk: {name}"),
            is_step: false,
        });
    }
    let desk_ids: Vec<Uuid> = desks.iter().map(|(id, _)| *id).collect();
    if !desk_ids.is_empty() {
        let workflows: Vec<(Uuid, String, String)> = sqlx::query_as(
            "SELECT DISTINCT ver.workflow_id, ver.title, ver.source \
               FROM workflow_bindings AS binding \
               JOIN workflow_binding_revisions AS rev \
                 ON rev.company_id = binding.company_id \
                AND rev.binding_id = binding.id \
                AND rev.revision = binding.configuration_revision \
               JOIN workflow_versions AS ver \
                 ON ver.company_id = rev.company_id \
                AND ver.id = rev.version_id \
              WHERE binding.company_id = $1 \
                AND binding.active = true \
                AND binding.channel_id = ANY($2) \
              ORDER BY ver.title ASC, ver.workflow_id ASC",
        )
        .bind(company.as_uuid())
        .bind(&desk_ids)
        .fetch_all(&mut **tx)
        .await?;
        let mut seen = BTreeSet::new();
        for (wf_id, title, source) in workflows {
            if let Ok(doc) = serde_yaml::from_str::<Value>(&source)
                && let Some(steps) = doc.get("steps").and_then(Value::as_object)
            {
                for (step_key, step) in steps {
                    if step
                        .get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|t| ModelStep::of(t).is_some())
                        && seen.insert((wf_id, step_key.clone()))
                    {
                        choices.push(LearningScopeChoice {
                            value: format!("step:{wf_id}:{step_key}"),
                            label: format!("Step: {title} · {step_key}"),
                            is_step: true,
                        });
                    }
                }
            }
        }
    }
    Ok(choices)
}

pub(crate) fn encode_scope_value(scope: &Value) -> String {
    let Some(obj) = scope.as_object() else {
        return String::new();
    };
    match obj
        .get("kind")
        .or_else(|| obj.get("scope"))
        .and_then(Value::as_str)
    {
        Some("department") => format!(
            "dept:{}",
            obj.get("department_id")
                .and_then(Value::as_str)
                .unwrap_or("")
        ),
        Some("desk") => format!(
            "desk:{}",
            obj.get("channel_id").and_then(Value::as_str).unwrap_or("")
        ),
        Some("step") => format!(
            "step:{}:{}",
            obj.get("workflow_id").and_then(Value::as_str).unwrap_or(""),
            obj.get("step_key").and_then(Value::as_str).unwrap_or(""),
        ),
        _ => String::new(),
    }
}
