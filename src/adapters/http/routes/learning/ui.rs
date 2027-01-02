//! HTMX UI handlers for department, desk, and workflow learning panels.
use std::collections::BTreeSet;

use axum::{
    Form,
    extract::{Path, Query, State},
    response::Html,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::adapters::http::pages::LearningPanelFeedback;

use super::{LearningRouteState, active_workflow_model_step_descriptors, learning_uc};
use crate::{
    adapters::http::{auth::AuthenticatedUser, pages},
    app_error::{AppError, AppResult},
    application::learning::{
        AddLearning, ConfigureLearningPass, LearningOwnerScope, SetDepartmentMode, SetDeskMode,
        SupersedeLearning,
    },
    domain::workflow::{CompanyId, WorkflowId},
    entities::{
        access_level::AccessLevel,
        department::DepartmentId,
        learning::{
            FoldLearningsInput, FoldTarget, LearningId, LearningKind, LearningMode, LearningScope,
        },
        skill::LayerSkillTarget,
    },
};

#[derive(Debug, Deserialize)]
pub(super) struct CompanyQuery {
    company_id: Uuid,
}

#[derive(Debug, Deserialize)]
pub(super) struct WorkflowFoldQuery {
    company_id: Uuid,
    #[serde(default)]
    step_key: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct OrphanMoveForm {
    from_step: String,
    to_step: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct OrphanRetireForm {
    from_step: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct ModeForm {
    mode: String,
    expected_revision: i64,
    reason: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct PassConfigForm {
    #[serde(default)]
    interval_seconds: Option<String>,
    #[serde(default)]
    analyst_agent_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RuleForm {
    #[serde(default)]
    command_key: String,
    text: String,
    #[serde(default)]
    access_level: i16,
}

#[derive(Debug, Deserialize)]
pub(super) struct EditForm {
    text: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    access_level: i16,
}

#[derive(Debug, Deserialize)]
pub(super) struct StepLearningForm {
    #[serde(default)]
    command_key: String,
    step_key: String,
    kind: String,
    text: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    access_level: i16,
}

fn parse_level(raw: i16) -> AppResult<AccessLevel> {
    AccessLevel::try_from(raw).map_err(|err| AppError::BadRequest(err.into()))
}

fn inline_error_message<T>(
    result: AppResult<T>,
    ok_status: &'static str,
) -> AppResult<(Option<&'static str>, Option<String>)> {
    match result {
        Ok(_) => Ok((Some(ok_status), None)),
        Err(error @ AppError::CloneOnlySetup) => Ok((None, Some(error.to_string()))),
        Err(AppError::BadRequest(msg) | AppError::Conflict(msg) | AppError::Forbidden(msg)) => {
            Ok((None, Some(msg)))
        }
        Err(err) => Err(err),
    }
}

async fn render_dept(
    state: &LearningRouteState,
    actor: Uuid,
    company_id: Uuid,
    department_id: DepartmentId,
    feedback: LearningPanelFeedback<'_>,
) -> AppResult<Html<String>> {
    let overview = learning_uc(state)
        .department_overview(actor, CompanyId::new(company_id), department_id)
        .await?;
    Ok(Html(pages::department_learning_section(
        company_id,
        department_id,
        &overview,
        feedback,
    )))
}

pub(super) async fn ui_set_department_mode(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(department_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<ModeForm>,
) -> AppResult<Html<String>> {
    let dept = DepartmentId::new(department_id);
    let Some(mode) = LearningMode::parse(form.mode.trim()) else {
        return render_dept(
            &state,
            auth.id,
            query.company_id,
            dept,
            LearningPanelFeedback {
                status: None,
                error: Some("Invalid learning mode."),
                ..Default::default()
            },
        )
        .await;
    };
    let (status, error) = inline_error_message(
        learning_uc(&state)
            .set_department_mode(
                auth.id,
                CompanyId::new(query.company_id),
                dept,
                SetDepartmentMode {
                    mode,
                    expected_revision: form.expected_revision,
                    reason: form.reason,
                },
            )
            .await,
        "Learning mode saved.",
    )?;
    render_dept(
        &state,
        auth.id,
        query.company_id,
        dept,
        LearningPanelFeedback {
            status,
            error: error.as_deref(),
            ..Default::default()
        },
    )
    .await
}

pub(super) async fn ui_configure_learning_pass(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(department_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<PassConfigForm>,
) -> AppResult<Html<String>> {
    let dept = DepartmentId::new(department_id);
    let interval_seconds = match form
        .interval_seconds
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => match raw.parse::<i64>() {
            Ok(v) => Some(v),
            Err(_) => {
                return render_dept(
                    &state,
                    auth.id,
                    query.company_id,
                    dept,
                    LearningPanelFeedback {
                        status: None,
                        error: Some("Invalid pass interval."),
                        ..Default::default()
                    },
                )
                .await;
            }
        },
        None => None,
    };
    let analyst_agent_id = match form
        .analyst_agent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => match Uuid::parse_str(raw) {
            Ok(id) => Some(id),
            Err(_) => {
                return render_dept(
                    &state,
                    auth.id,
                    query.company_id,
                    dept,
                    LearningPanelFeedback {
                        status: None,
                        error: Some("Invalid analyst agent."),
                        ..Default::default()
                    },
                )
                .await;
            }
        },
        None => None,
    };
    let (status, error) = inline_error_message(
        learning_uc(&state)
            .configure_pass(
                auth.id,
                CompanyId::new(query.company_id),
                dept,
                ConfigureLearningPass {
                    interval_seconds,
                    analyst_agent_id,
                },
            )
            .await,
        "Learning pass configuration saved.",
    )?;
    render_dept(
        &state,
        auth.id,
        query.company_id,
        dept,
        LearningPanelFeedback {
            status,
            error: error.as_deref(),
            ..Default::default()
        },
    )
    .await
}

pub(super) async fn ui_add_department_learning(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(department_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<RuleForm>,
) -> AppResult<Html<String>> {
    let dept = DepartmentId::new(department_id);
    let level = match parse_level(form.access_level) {
        Ok(level) => level,
        Err(err) => {
            return render_dept(
                &state,
                auth.id,
                query.company_id,
                dept,
                LearningPanelFeedback {
                    status: None,
                    error: Some(&err.to_string()),
                    retry_add_key: Some(&form.command_key),
                },
            )
            .await;
        }
    };
    let (status, error) = inline_error_message(
        learning_uc(&state)
            .add_manual_keyed(
                auth.id,
                CompanyId::new(query.company_id),
                AddLearning {
                    scope: LearningScope::Department {
                        department_id: dept,
                    },
                    kind: LearningKind::Rule,
                    text: form.text,
                    label: None,
                    access_level: level,
                },
                &form.command_key,
            )
            .await,
        "Rule added.",
    )?;
    render_dept(
        &state,
        auth.id,
        query.company_id,
        dept,
        LearningPanelFeedback {
            status,
            error: error.as_deref(),
            retry_add_key: error.as_ref().map(|_| form.command_key.as_str()),
        },
    )
    .await
}

pub(super) async fn ui_supersede_department_learning(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((department_id, learning_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<EditForm>,
) -> AppResult<Html<String>> {
    let dept = DepartmentId::new(department_id);
    let level = match parse_level(form.access_level) {
        Ok(level) => level,
        Err(err) => {
            return render_dept(
                &state,
                auth.id,
                query.company_id,
                dept,
                LearningPanelFeedback {
                    status: None,
                    error: Some(&err.to_string()),
                    ..Default::default()
                },
            )
            .await;
        }
    };
    let (status, error) = inline_error_message(
        learning_uc(&state)
            .supersede_manual(
                auth.id,
                CompanyId::new(query.company_id),
                LearningId::new(learning_id),
                Some(LearningOwnerScope::Department(dept)),
                SupersedeLearning {
                    text: form.text,
                    label: form.label,
                    access_level: Some(level),
                },
            )
            .await,
        "Rule updated.",
    )?;
    render_dept(
        &state,
        auth.id,
        query.company_id,
        dept,
        LearningPanelFeedback {
            status,
            error: error.as_deref(),
            ..Default::default()
        },
    )
    .await
}

pub(super) async fn ui_retire_department_learning(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((department_id, learning_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let dept = DepartmentId::new(department_id);
    let (status, error) = inline_error_message(
        learning_uc(&state)
            .retire_manual(
                auth.id,
                CompanyId::new(query.company_id),
                LearningId::new(learning_id),
                Some(LearningOwnerScope::Department(dept)),
            )
            .await,
        "Rule retired.",
    )?;
    render_dept(
        &state,
        auth.id,
        query.company_id,
        dept,
        LearningPanelFeedback {
            status,
            error: error.as_deref(),
            ..Default::default()
        },
    )
    .await
}

async fn render_desk(
    state: &LearningRouteState,
    actor: Uuid,
    company_id: Uuid,
    channel_id: Uuid,
    feedback: LearningPanelFeedback<'_>,
) -> AppResult<Html<String>> {
    let overview = learning_uc(state)
        .desk_overview(actor, CompanyId::new(company_id), channel_id)
        .await?;
    Ok(Html(pages::desk_learning_card(
        company_id, &overview, feedback,
    )))
}

pub(super) async fn ui_desk_learning_card(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(channel_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    render_desk(
        &state,
        auth.id,
        query.company_id,
        channel_id,
        LearningPanelFeedback::default(),
    )
    .await
}

pub(super) async fn ui_set_desk_mode(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(channel_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<ModeForm>,
) -> AppResult<Html<String>> {
    let trimmed = form.mode.trim();
    let mode = if trimmed.is_empty() {
        None
    } else {
        match LearningMode::parse(trimmed) {
            Some(mode) => Some(mode),
            None => {
                return render_desk(
                    &state,
                    auth.id,
                    query.company_id,
                    channel_id,
                    LearningPanelFeedback {
                        status: None,
                        error: Some("Invalid learning mode."),
                        ..Default::default()
                    },
                )
                .await;
            }
        }
    };
    let (status, error) = inline_error_message(
        learning_uc(&state)
            .set_desk_mode(
                auth.id,
                CompanyId::new(query.company_id),
                channel_id,
                SetDeskMode {
                    mode,
                    expected_revision: form.expected_revision,
                    reason: form.reason,
                },
            )
            .await,
        "Desk learning override saved.",
    )?;
    render_desk(
        &state,
        auth.id,
        query.company_id,
        channel_id,
        LearningPanelFeedback {
            status,
            error: error.as_deref(),
            ..Default::default()
        },
    )
    .await
}

pub(super) async fn ui_add_desk_learning(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(channel_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<RuleForm>,
) -> AppResult<Html<String>> {
    let level = match parse_level(form.access_level) {
        Ok(level) => level,
        Err(err) => {
            return render_desk(
                &state,
                auth.id,
                query.company_id,
                channel_id,
                LearningPanelFeedback {
                    status: None,
                    error: Some(&err.to_string()),
                    retry_add_key: Some(&form.command_key),
                },
            )
            .await;
        }
    };
    let (status, error) = inline_error_message(
        learning_uc(&state)
            .add_manual_keyed(
                auth.id,
                CompanyId::new(query.company_id),
                AddLearning {
                    scope: LearningScope::Desk { channel_id },
                    kind: LearningKind::Rule,
                    text: form.text,
                    label: None,
                    access_level: level,
                },
                &form.command_key,
            )
            .await,
        "Desk rule added.",
    )?;
    render_desk(
        &state,
        auth.id,
        query.company_id,
        channel_id,
        LearningPanelFeedback {
            status,
            error: error.as_deref(),
            retry_add_key: error.as_ref().map(|_| form.command_key.as_str()),
        },
    )
    .await
}

pub(super) async fn ui_supersede_desk_learning(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((channel_id, learning_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<EditForm>,
) -> AppResult<Html<String>> {
    let level = match parse_level(form.access_level) {
        Ok(level) => level,
        Err(err) => {
            return render_desk(
                &state,
                auth.id,
                query.company_id,
                channel_id,
                LearningPanelFeedback {
                    status: None,
                    error: Some(&err.to_string()),
                    ..Default::default()
                },
            )
            .await;
        }
    };
    let (status, error) = inline_error_message(
        learning_uc(&state)
            .supersede_manual(
                auth.id,
                CompanyId::new(query.company_id),
                LearningId::new(learning_id),
                Some(LearningOwnerScope::Desk(channel_id)),
                SupersedeLearning {
                    text: form.text,
                    label: form.label,
                    access_level: Some(level),
                },
            )
            .await,
        "Desk rule updated.",
    )?;
    render_desk(
        &state,
        auth.id,
        query.company_id,
        channel_id,
        LearningPanelFeedback {
            status,
            error: error.as_deref(),
            ..Default::default()
        },
    )
    .await
}

pub(super) async fn ui_retire_desk_learning(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((channel_id, learning_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let (status, error) = inline_error_message(
        learning_uc(&state)
            .retire_manual(
                auth.id,
                CompanyId::new(query.company_id),
                LearningId::new(learning_id),
                Some(LearningOwnerScope::Desk(channel_id)),
            )
            .await,
        "Desk rule retired.",
    )?;
    render_desk(
        &state,
        auth.id,
        query.company_id,
        channel_id,
        LearningPanelFeedback {
            status,
            error: error.as_deref(),
            ..Default::default()
        },
    )
    .await
}

async fn render_workflow(
    state: &LearningRouteState,
    actor: Uuid,
    company_id: Uuid,
    workflow_id: WorkflowId,
    feedback: LearningPanelFeedback<'_>,
) -> AppResult<Html<String>> {
    let overview = learning_uc(state)
        .workflow_overview(actor, CompanyId::new(company_id), workflow_id)
        .await?;
    let active_steps =
        active_workflow_model_step_descriptors(&state.workflow, company_id, workflow_id, None)
            .await?;
    Ok(Html(pages::workflow_learnings_panel(
        company_id,
        &overview,
        &active_steps,
        feedback,
    )))
}

pub(super) async fn ui_add_workflow_learning(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(workflow_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<StepLearningForm>,
) -> AppResult<Html<String>> {
    let wf = WorkflowId::new(workflow_id);
    let Some(kind) = LearningKind::parse(form.kind.trim()) else {
        return render_workflow(
            &state,
            auth.id,
            query.company_id,
            wf,
            LearningPanelFeedback {
                status: None,
                error: Some("Invalid learning kind."),
                retry_add_key: Some(&form.command_key),
            },
        )
        .await;
    };
    let level = match parse_level(form.access_level) {
        Ok(level) => level,
        Err(err) => {
            return render_workflow(
                &state,
                auth.id,
                query.company_id,
                wf,
                LearningPanelFeedback {
                    status: None,
                    error: Some(&err.to_string()),
                    retry_add_key: Some(&form.command_key),
                },
            )
            .await;
        }
    };
    let label = form.label.filter(|v| !v.trim().is_empty());
    let (status, error) = inline_error_message(
        learning_uc(&state)
            .add_manual_keyed(
                auth.id,
                CompanyId::new(query.company_id),
                AddLearning {
                    scope: LearningScope::Step {
                        workflow_id: wf,
                        step_key: form.step_key,
                    },
                    kind,
                    text: form.text,
                    label,
                    access_level: level,
                },
                &form.command_key,
            )
            .await,
        "Step learning added.",
    )?;
    render_workflow(
        &state,
        auth.id,
        query.company_id,
        wf,
        LearningPanelFeedback {
            status,
            error: error.as_deref(),
            retry_add_key: error.as_ref().map(|_| form.command_key.as_str()),
        },
    )
    .await
}

pub(super) async fn ui_supersede_workflow_learning(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((workflow_id, learning_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<EditForm>,
) -> AppResult<Html<String>> {
    let wf = WorkflowId::new(workflow_id);
    let level = match parse_level(form.access_level) {
        Ok(level) => level,
        Err(err) => {
            return render_workflow(
                &state,
                auth.id,
                query.company_id,
                wf,
                LearningPanelFeedback {
                    status: None,
                    error: Some(&err.to_string()),
                    ..Default::default()
                },
            )
            .await;
        }
    };
    let (status, error) = inline_error_message(
        learning_uc(&state)
            .supersede_manual(
                auth.id,
                CompanyId::new(query.company_id),
                LearningId::new(learning_id),
                Some(LearningOwnerScope::Workflow(wf)),
                SupersedeLearning {
                    text: form.text,
                    label: form.label,
                    access_level: Some(level),
                },
            )
            .await,
        "Step learning updated.",
    )?;
    render_workflow(
        &state,
        auth.id,
        query.company_id,
        wf,
        LearningPanelFeedback {
            status,
            error: error.as_deref(),
            ..Default::default()
        },
    )
    .await
}

pub(super) async fn ui_retire_workflow_learning(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((workflow_id, learning_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let wf = WorkflowId::new(workflow_id);
    let (status, error) = inline_error_message(
        learning_uc(&state)
            .retire_manual(
                auth.id,
                CompanyId::new(query.company_id),
                LearningId::new(learning_id),
                Some(LearningOwnerScope::Workflow(wf)),
            )
            .await,
        "Step learning retired.",
    )?;
    render_workflow(
        &state,
        auth.id,
        query.company_id,
        wf,
        LearningPanelFeedback {
            status,
            error: error.as_deref(),
            ..Default::default()
        },
    )
    .await
}

pub(super) async fn ui_learning_usage(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(learning_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let usage = learning_uc(&state)
        .learning_recent_use(
            auth.id,
            CompanyId::new(query.company_id),
            LearningId::new(learning_id),
            10,
        )
        .await?;
    Ok(Html(pages::practice_recent_use_fragment(
        query.company_id,
        &usage,
    )))
}

pub(super) async fn ui_retired_history(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Query(query): Query<super::HistoryQuery>,
) -> AppResult<Html<String>> {
    let company = query
        .company_id
        .ok_or_else(|| AppError::BadRequest("Company is required.".into()))?;
    let scope = query.scope();
    let page = learning_uc(&state)
        .retired_history(auth.id, CompanyId::new(company), scope, query.cursor()?)
        .await?;
    Ok(Html(pages::retired_learning_history(company, scope, &page)))
}

pub(super) async fn ui_department_learning_panel(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(department_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    render_dept(
        &state,
        auth.id,
        query.company_id,
        DepartmentId::new(department_id),
        LearningPanelFeedback::default(),
    )
    .await
}

pub(super) async fn ui_workflow_learning_panel(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(workflow_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    render_workflow(
        &state,
        auth.id,
        query.company_id,
        WorkflowId::new(workflow_id),
        LearningPanelFeedback::default(),
    )
    .await
}

struct ParsedFoldForm {
    step_key: Option<String>,
    absorbs: Vec<LearningId>,
    target: FoldTarget,
    instructions: String,
}

fn parse_fold_form(body: &str) -> AppResult<ParsedFoldForm> {
    let mut step_key = None;
    let mut absorbs = Vec::new();
    let mut target_skill = String::new();
    let mut new_slug = String::new();
    let mut new_name = String::new();
    let mut new_description = String::new();
    let mut instructions = String::new();

    for (key, value) in url::form_urlencoded::parse(body.as_bytes()) {
        match key.as_ref() {
            "step_key" => {
                let v = value.trim();
                if !v.is_empty() {
                    step_key = Some(v.to_owned());
                }
            }
            "absorbs" => {
                let id = Uuid::parse_str(value.trim()).map_err(|_| {
                    AppError::BadRequest("Invalid learning ID in fold form.".into())
                })?;
                absorbs.push(LearningId::new(id));
            }
            "target_skill" => target_skill = value.trim().to_owned(),
            "new_slug" => new_slug = value.trim().to_owned(),
            "new_name" => new_name = value.trim().to_owned(),
            "new_description" => new_description = value.trim().to_owned(),
            "instructions" => instructions = value.into_owned(),
            _ => {}
        }
    }

    let target = if target_skill.is_empty() {
        FoldTarget::New {
            slug: new_slug,
            name: new_name,
            description: new_description,
        }
    } else {
        let Some((sid, rid)) = target_skill.split_once(':') else {
            return Err(AppError::BadRequest(
                "Invalid target skill selection.".into(),
            ));
        };
        let skill_id = Uuid::parse_str(sid)
            .map_err(|_| AppError::BadRequest("Invalid target skill ID.".into()))?;
        let expected_revision_id = Uuid::parse_str(rid)
            .map_err(|_| AppError::BadRequest("Invalid expected revision ID.".into()))?;
        FoldTarget::Existing {
            skill_id,
            expected_revision_id,
        }
    };

    Ok(ParsedFoldForm {
        step_key,
        absorbs,
        target,
        instructions,
    })
}

async fn fold_skill_usage(
    state: &LearningRouteState,
    actor: Uuid,
    company: Uuid,
    attached: &[crate::entities::skill::LayerSkillAttachment],
) -> AppResult<std::collections::BTreeMap<Uuid, crate::entities::skill::SkillWhereUsed>> {
    let mut usage = std::collections::BTreeMap::new();
    for skill in attached.iter().filter(|skill| !skill.restricted) {
        match state
            .skill_use_cases
            .where_used(actor, company, skill.skill_id)
            .await
        {
            Ok(row) => {
                usage.insert(skill.skill_id, row);
            }
            Err(AppError::NotFound(_)) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(usage)
}

async fn render_department_fold(
    state: &LearningRouteState,
    actor: Uuid,
    company_id: Uuid,
    department_id: DepartmentId,
    status: Option<&str>,
    error: Option<&str>,
) -> AppResult<Html<String>> {
    let dept = department_id.as_uuid();
    let overview = learning_uc(state)
        .department_overview(actor, CompanyId::new(company_id), department_id)
        .await?;
    let attached = state
        .skill_use_cases
        .list_layer_skills(
            actor,
            company_id,
            LayerSkillTarget::Department {
                department_id: dept,
            },
        )
        .await?;
    let empty_steps = BTreeSet::new();
    let skill_usage = fold_skill_usage(state, actor, company_id, &attached).await?;
    Ok(Html(pages::fold_learnings_panel(
        &pages::FoldPanelContext {
            container_id: "department-learning-section",
            title: "Fold department rules into a skill",
            post_action: &format!("/ui/departments/{dept}/learnings/fold?company_id={company_id}"),
            cancel_url: &format!("/ui/departments/{dept}/learnings/panel?company_id={company_id}"),
            step_key: None,
            step_choices: &empty_steps,
            learnings: &overview.active,
            attached_skills: &attached,
            skill_usage: &skill_usage,
            status,
            error,
        },
    )))
}

pub(super) async fn ui_department_fold_form(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(department_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    render_department_fold(
        &state,
        auth.id,
        query.company_id,
        DepartmentId::new(department_id),
        None,
        None,
    )
    .await
}

pub(super) async fn ui_fold_department_learnings(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(department_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    body: String,
) -> AppResult<Html<String>> {
    let dept = DepartmentId::new(department_id);
    let parsed = match parse_fold_form(&body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return render_department_fold(
                &state,
                auth.id,
                query.company_id,
                dept,
                None,
                Some(&err.to_string()),
            )
            .await;
        }
    };
    match learning_uc(&state)
        .fold_manual(
            auth.id,
            CompanyId::new(query.company_id),
            FoldLearningsInput {
                scope: LearningScope::Department {
                    department_id: dept,
                },
                target: parsed.target,
                instructions: parsed.instructions,
                absorbs: parsed.absorbs,
            },
        )
        .await
    {
        Ok(result) => {
            let msg = format!(
                "Folded {} learning(s) into skill revision #{}.",
                result.retired_learnings.len(),
                result.revision_number
            );
            render_dept(
                &state,
                auth.id,
                query.company_id,
                dept,
                LearningPanelFeedback {
                    status: Some(&msg),
                    error: None,
                    ..Default::default()
                },
            )
            .await
        }
        Err(AppError::BadRequest(msg) | AppError::Conflict(msg) | AppError::Forbidden(msg)) => {
            render_department_fold(&state, auth.id, query.company_id, dept, None, Some(&msg)).await
        }
        Err(err) => Err(err),
    }
}

async fn render_desk_fold(
    state: &LearningRouteState,
    actor: Uuid,
    company_id: Uuid,
    channel_id: Uuid,
    status: Option<&str>,
    error: Option<&str>,
) -> AppResult<Html<String>> {
    let overview = learning_uc(state)
        .desk_overview(actor, CompanyId::new(company_id), channel_id)
        .await?;
    let attached = state
        .skill_use_cases
        .list_layer_skills(actor, company_id, LayerSkillTarget::Desk { channel_id })
        .await?;
    let empty_steps = BTreeSet::new();
    let skill_usage = fold_skill_usage(state, actor, company_id, &attached).await?;
    Ok(Html(pages::fold_learnings_panel(
        &pages::FoldPanelContext {
            container_id: "channel-learning-card",
            title: "Fold desk rules into a skill",
            post_action: &format!(
                "/ui/channels/{channel_id}/learnings/fold?company_id={company_id}"
            ),
            cancel_url: &format!("/ui/channels/{channel_id}/learning?company_id={company_id}"),
            step_key: None,
            step_choices: &empty_steps,
            learnings: &overview.active,
            attached_skills: &attached,
            skill_usage: &skill_usage,
            status,
            error,
        },
    )))
}

pub(super) async fn ui_desk_fold_form(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(channel_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    render_desk_fold(&state, auth.id, query.company_id, channel_id, None, None).await
}

pub(super) async fn ui_fold_desk_learnings(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(channel_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    body: String,
) -> AppResult<Html<String>> {
    let parsed = match parse_fold_form(&body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return render_desk_fold(
                &state,
                auth.id,
                query.company_id,
                channel_id,
                None,
                Some(&err.to_string()),
            )
            .await;
        }
    };
    match learning_uc(&state)
        .fold_manual(
            auth.id,
            CompanyId::new(query.company_id),
            FoldLearningsInput {
                scope: LearningScope::Desk { channel_id },
                target: parsed.target,
                instructions: parsed.instructions,
                absorbs: parsed.absorbs,
            },
        )
        .await
    {
        Ok(result) => {
            let msg = format!(
                "Folded {} learning(s) into skill revision #{}.",
                result.retired_learnings.len(),
                result.revision_number
            );
            render_desk(
                &state,
                auth.id,
                query.company_id,
                channel_id,
                LearningPanelFeedback {
                    status: Some(&msg),
                    error: None,
                    ..Default::default()
                },
            )
            .await
        }
        Err(AppError::BadRequest(msg) | AppError::Conflict(msg) | AppError::Forbidden(msg)) => {
            render_desk_fold(
                &state,
                auth.id,
                query.company_id,
                channel_id,
                None,
                Some(&msg),
            )
            .await
        }
        Err(err) => Err(err),
    }
}

async fn render_workflow_fold(
    state: &LearningRouteState,
    actor: Uuid,
    company_id: Uuid,
    workflow_id: WorkflowId,
    step_key: Option<&str>,
    status: Option<&str>,
    error: Option<&str>,
) -> AppResult<Html<String>> {
    let wf = workflow_id.as_uuid();
    let overview = learning_uc(state)
        .workflow_overview(actor, CompanyId::new(company_id), workflow_id)
        .await?;
    let step_choices: BTreeSet<String> = overview
        .active
        .iter()
        .filter(|item| !item.restricted)
        .filter_map(|item| match &item.scope {
            LearningScope::Step { step_key, .. } => Some(step_key.clone()),
            _ => None,
        })
        .collect();
    let effective_step = step_key
        .filter(|step| step_choices.contains(*step))
        .map(str::to_owned)
        .or_else(|| step_choices.iter().next().cloned());
    let attached = match effective_step.as_deref() {
        Some(step) => {
            state
                .skill_use_cases
                .list_layer_skills(
                    actor,
                    company_id,
                    LayerSkillTarget::Step {
                        workflow_id: wf,
                        step_key: step.to_owned(),
                    },
                )
                .await?
        }
        None => Vec::new(),
    };
    let skill_usage = fold_skill_usage(state, actor, company_id, &attached).await?;
    Ok(Html(pages::fold_learnings_panel(
        &pages::FoldPanelContext {
            container_id: "workflow-learnings-panel",
            title: "Fold step learnings into a skill",
            post_action: &format!("/ui/workflows/{wf}/learnings/fold?company_id={company_id}"),
            cancel_url: &format!("/ui/workflows/{wf}/learnings/panel?company_id={company_id}"),
            step_key: effective_step.as_deref(),
            step_choices: &step_choices,
            learnings: &overview.active,
            attached_skills: &attached,
            skill_usage: &skill_usage,
            status,
            error,
        },
    )))
}

pub(super) async fn ui_workflow_fold_form(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(workflow_id): Path<Uuid>,
    Query(query): Query<WorkflowFoldQuery>,
) -> AppResult<Html<String>> {
    render_workflow_fold(
        &state,
        auth.id,
        query.company_id,
        WorkflowId::new(workflow_id),
        query.step_key.as_deref(),
        None,
        None,
    )
    .await
}

pub(super) async fn ui_fold_workflow_learnings(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(workflow_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    body: String,
) -> AppResult<Html<String>> {
    let wf = WorkflowId::new(workflow_id);
    let parsed = match parse_fold_form(&body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return render_workflow_fold(
                &state,
                auth.id,
                query.company_id,
                wf,
                None,
                None,
                Some(&err.to_string()),
            )
            .await;
        }
    };
    let Some(step_key) = parsed.step_key.clone() else {
        return render_workflow_fold(
            &state,
            auth.id,
            query.company_id,
            wf,
            None,
            None,
            Some("Choose a step key to fold."),
        )
        .await;
    };
    match learning_uc(&state)
        .fold_manual(
            auth.id,
            CompanyId::new(query.company_id),
            FoldLearningsInput {
                scope: LearningScope::Step {
                    workflow_id: wf,
                    step_key: step_key.clone(),
                },
                target: parsed.target,
                instructions: parsed.instructions,
                absorbs: parsed.absorbs,
            },
        )
        .await
    {
        Ok(result) => {
            let msg = format!(
                "Folded {} step learning(s) into skill revision #{}.",
                result.retired_learnings.len(),
                result.revision_number
            );
            render_workflow(
                &state,
                auth.id,
                query.company_id,
                wf,
                LearningPanelFeedback {
                    status: Some(&msg),
                    error: None,
                    ..Default::default()
                },
            )
            .await
        }
        Err(AppError::BadRequest(msg) | AppError::Conflict(msg) | AppError::Forbidden(msg)) => {
            render_workflow_fold(
                &state,
                auth.id,
                query.company_id,
                wf,
                Some(&step_key),
                None,
                Some(&msg),
            )
            .await
        }
        Err(err) => Err(err),
    }
}

pub(super) async fn ui_move_workflow_orphans(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(workflow_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<OrphanMoveForm>,
) -> AppResult<Html<String>> {
    let wf = WorkflowId::new(workflow_id);
    let (status, error) = match learning_uc(&state)
        .move_orphan_step_practices(
            auth.id,
            CompanyId::new(query.company_id),
            wf,
            form.from_step.trim(),
            form.to_step.trim(),
        )
        .await
    {
        Ok(count) => (
            Some(format!("Moved {count} orphaned step practice(s).")),
            None,
        ),
        Err(AppError::BadRequest(msg) | AppError::Conflict(msg) | AppError::Forbidden(msg)) => {
            (None, Some(msg))
        }
        Err(err) => return Err(err),
    };
    render_workflow(
        &state,
        auth.id,
        query.company_id,
        wf,
        LearningPanelFeedback {
            status: status.as_deref(),
            error: error.as_deref(),
            ..Default::default()
        },
    )
    .await
}

pub(super) async fn ui_retire_workflow_orphans(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(workflow_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<OrphanRetireForm>,
) -> AppResult<Html<String>> {
    let wf = WorkflowId::new(workflow_id);
    let (status, error) = match learning_uc(&state)
        .retire_orphan_step_practices(
            auth.id,
            CompanyId::new(query.company_id),
            wf,
            form.from_step.trim(),
        )
        .await
    {
        Ok(count) => (
            Some(format!("Retired {count} orphaned step practice(s).")),
            None,
        ),
        Err(AppError::BadRequest(msg) | AppError::Conflict(msg) | AppError::Forbidden(msg)) => {
            (None, Some(msg))
        }
        Err(err) => return Err(err),
    };
    render_workflow(
        &state,
        auth.id,
        query.company_id,
        wf,
        LearningPanelFeedback {
            status: status.as_deref(),
            error: error.as_deref(),
            ..Default::default()
        },
    )
    .await
}
