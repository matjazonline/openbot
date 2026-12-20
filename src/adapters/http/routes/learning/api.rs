//! JSON API handlers for feedback learnings and learning modes.
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{LearningRouteState, learning_uc};
use crate::{
    adapters::http::auth::AuthenticatedUser,
    app_error::AppResult,
    application::learning::{
        AddLearning, ConfigureLearningPass, DepartmentLearningOverview, DeskLearningOverview,
        SetDepartmentMode, SetDeskMode, SupersedeLearning, WorkflowLearningOverview,
    },
    domain::workflow::{CompanyId, WorkflowId},
    entities::{
        access_level::AccessLevel,
        department::DepartmentId,
        learning::{
            AnalystAgentOption, DepartmentLearningSettings, DeskLearningSettings,
            DeskLearningSummary, FoldLearningsInput, FoldResult, FoldTarget, LearningId,
            LearningKind, LearningMode, LearningScope, LearningView, PracticeRecentUse,
        },
    },
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddRulePayload {
    pub command_key: String,
    pub text: String,
    #[serde(default)]
    pub access_level: Option<AccessLevel>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddStepLearningPayload {
    pub command_key: String,
    pub step_key: String,
    pub kind: LearningKind,
    pub text: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub access_level: Option<AccessLevel>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SupersedePayload {
    pub text: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub access_level: Option<AccessLevel>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DepartmentModePayload {
    pub mode: LearningMode,
    pub expected_revision: i64,
    pub reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeskModePayload {
    pub mode: Option<LearningMode>,
    pub expected_revision: i64,
    pub reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LearningPassPayload {
    #[serde(default)]
    pub interval_seconds: Option<i64>,
    #[serde(default)]
    pub analyst_agent_id: Option<Uuid>,
}

#[derive(Debug, Serialize)]
pub(super) struct DepartmentLearningResponse {
    settings: DepartmentLearningSettings,
    active: Vec<LearningView>,
    retired: crate::application::learning::LearningHistoryPage,
    desks: Vec<DeskLearningSummary>,
    analyst_options: Vec<AnalystAgentOption>,
}

impl From<DepartmentLearningOverview> for DepartmentLearningResponse {
    fn from(value: DepartmentLearningOverview) -> Self {
        Self {
            settings: value.settings,
            active: value.active,
            retired: value.retired,
            desks: value.desks,
            analyst_options: value.analyst_options,
        }
    }
}

#[derive(Debug, Serialize)]
pub(super) struct DeskLearningResponse {
    settings: DeskLearningSettings,
    active: Vec<LearningView>,
    retired: crate::application::learning::LearningHistoryPage,
}

impl From<DeskLearningOverview> for DeskLearningResponse {
    fn from(value: DeskLearningOverview) -> Self {
        Self {
            settings: value.settings,
            active: value.active,
            retired: value.retired,
        }
    }
}

#[derive(Debug, Serialize)]
pub(super) struct WorkflowLearningResponse {
    workflow_id: WorkflowId,
    active: Vec<LearningView>,
    retired: crate::application::learning::LearningHistoryPage,
}

impl From<WorkflowLearningOverview> for WorkflowLearningResponse {
    fn from(value: WorkflowLearningOverview) -> Self {
        Self {
            workflow_id: value.workflow_id,
            active: value.active,
            retired: value.retired,
        }
    }
}

pub(super) async fn retired_history_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(company_id): Path<Uuid>,
    Query(query): Query<super::HistoryQuery>,
) -> AppResult<Json<crate::application::learning::LearningHistoryPage>> {
    Ok(Json(
        learning_uc(&state)
            .retired_history(
                auth.id,
                CompanyId::new(company_id),
                query.scope(),
                query.cursor()?,
            )
            .await?,
    ))
}

pub(super) async fn list_department_learnings_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<DepartmentLearningResponse>> {
    let overview = learning_uc(&state)
        .department_overview(
            auth.id,
            CompanyId::new(company_id),
            DepartmentId::new(department_id),
        )
        .await?;
    Ok(Json(overview.into()))
}

pub(super) async fn add_department_learning_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<AddRulePayload>,
) -> AppResult<impl IntoResponse> {
    let created = learning_uc(&state)
        .add_manual_keyed(
            auth.id,
            CompanyId::new(company_id),
            AddLearning {
                scope: LearningScope::Department {
                    department_id: DepartmentId::new(department_id),
                },
                kind: LearningKind::Rule,
                text: payload.text,
                label: None,
                access_level: payload.access_level.unwrap_or(AccessLevel::PUBLIC),
            },
            &payload.command_key,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

pub(super) async fn set_department_mode_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<DepartmentModePayload>,
) -> AppResult<Json<DepartmentLearningSettings>> {
    let settings = learning_uc(&state)
        .set_department_mode(
            auth.id,
            CompanyId::new(company_id),
            DepartmentId::new(department_id),
            SetDepartmentMode {
                mode: payload.mode,
                expected_revision: payload.expected_revision,
                reason: payload.reason,
            },
        )
        .await?;
    Ok(Json(settings))
}

pub(super) async fn configure_learning_pass_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<LearningPassPayload>,
) -> AppResult<Json<DepartmentLearningSettings>> {
    let settings = learning_uc(&state)
        .configure_pass(
            auth.id,
            CompanyId::new(company_id),
            DepartmentId::new(department_id),
            ConfigureLearningPass {
                interval_seconds: payload.interval_seconds,
                analyst_agent_id: payload.analyst_agent_id,
            },
        )
        .await?;
    Ok(Json(settings))
}

pub(super) async fn list_desk_learnings_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((company_id, channel_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<DeskLearningResponse>> {
    let overview = learning_uc(&state)
        .desk_overview(auth.id, CompanyId::new(company_id), channel_id)
        .await?;
    Ok(Json(overview.into()))
}

pub(super) async fn add_desk_learning_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((company_id, channel_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<AddRulePayload>,
) -> AppResult<impl IntoResponse> {
    let created = learning_uc(&state)
        .add_manual_keyed(
            auth.id,
            CompanyId::new(company_id),
            AddLearning {
                scope: LearningScope::Desk { channel_id },
                kind: LearningKind::Rule,
                text: payload.text,
                label: None,
                access_level: payload.access_level.unwrap_or(AccessLevel::PUBLIC),
            },
            &payload.command_key,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

pub(super) async fn set_desk_mode_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((company_id, channel_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<DeskModePayload>,
) -> AppResult<Json<DeskLearningSettings>> {
    let settings = learning_uc(&state)
        .set_desk_mode(
            auth.id,
            CompanyId::new(company_id),
            channel_id,
            SetDeskMode {
                mode: payload.mode,
                expected_revision: payload.expected_revision,
                reason: payload.reason,
            },
        )
        .await?;
    Ok(Json(settings))
}

pub(super) async fn list_workflow_learnings_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((company_id, workflow_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<WorkflowLearningResponse>> {
    let overview = learning_uc(&state)
        .workflow_overview(
            auth.id,
            CompanyId::new(company_id),
            WorkflowId::new(workflow_id),
        )
        .await?;
    Ok(Json(overview.into()))
}

pub(super) async fn add_workflow_learning_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((company_id, workflow_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<AddStepLearningPayload>,
) -> AppResult<impl IntoResponse> {
    let created = learning_uc(&state)
        .add_manual_keyed(
            auth.id,
            CompanyId::new(company_id),
            AddLearning {
                scope: LearningScope::Step {
                    workflow_id: WorkflowId::new(workflow_id),
                    step_key: payload.step_key,
                },
                kind: payload.kind,
                text: payload.text,
                label: payload.label,
                access_level: payload.access_level.unwrap_or(AccessLevel::PUBLIC),
            },
            &payload.command_key,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(created)))
}

pub(super) async fn supersede_learning_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((company_id, learning_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<SupersedePayload>,
) -> AppResult<Json<LearningView>> {
    let updated = learning_uc(&state)
        .supersede_manual(
            auth.id,
            CompanyId::new(company_id),
            LearningId::new(learning_id),
            None,
            SupersedeLearning {
                text: payload.text,
                label: payload.label,
                access_level: payload.access_level,
            },
        )
        .await?;
    Ok(Json(updated))
}

pub(super) async fn retire_learning_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((company_id, learning_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<LearningView>> {
    let retired = learning_uc(&state)
        .retire_manual(
            auth.id,
            CompanyId::new(company_id),
            LearningId::new(learning_id),
            None,
        )
        .await?;
    Ok(Json(retired))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoldLearningsPayload {
    pub scope: LearningScope,
    pub target: FoldTarget,
    pub instructions: String,
    pub absorbs: Vec<LearningId>,
}

pub(super) async fn fold_learnings_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path(company_id): Path<Uuid>,
    Json(payload): Json<FoldLearningsPayload>,
) -> AppResult<impl IntoResponse> {
    let result: FoldResult = learning_uc(&state)
        .fold_manual(
            auth.id,
            CompanyId::new(company_id),
            FoldLearningsInput {
                scope: payload.scope,
                target: payload.target,
                instructions: payload.instructions,
                absorbs: payload.absorbs,
            },
        )
        .await?;
    Ok((StatusCode::CREATED, Json(result)))
}

pub(super) async fn learning_usage_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((company_id, learning_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<PracticeRecentUse>> {
    let usage = learning_uc(&state)
        .learning_recent_use(
            auth.id,
            CompanyId::new(company_id),
            LearningId::new(learning_id),
            10,
        )
        .await?;
    Ok(Json(usage))
}

pub(super) async fn skill_revision_usage_json(
    auth: AuthenticatedUser,
    State(state): State<LearningRouteState>,
    Path((company_id, skill_id, revision_id)): Path<(Uuid, Uuid, Uuid)>,
) -> AppResult<Json<PracticeRecentUse>> {
    let mut map = learning_uc(&state)
        .skill_revision_recent_use(
            auth.id,
            CompanyId::new(company_id),
            skill_id,
            &[revision_id],
        )
        .await?;
    Ok(Json(map.remove(&revision_id).unwrap_or_default()))
}
