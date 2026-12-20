//! JSON API and HTMX UI endpoints for layer-attached skills on departments, desks, and
//! workflow steps (`plan/.archive/feedback-learning` 04 Batches B & D).

use std::sync::Arc;

use axum::{
    Form, Json, Router,
    extract::{FromRef, Path, Query, State},
    http::StatusCode,
    response::Html,
    routing::{delete, get, post, put},
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    adapters::http::{app_state::AppState, auth::AuthenticatedUser, pages},
    app_error::{AppError, AppResult},
    domain::workflow::WorkflowId,
    entities::skill::{LayerSkillAttachment, LayerSkillTarget, LayerSkillWarning},
    infra::workflow::WorkflowServices,
    use_cases::skill::{AttachLayerSkillResult, SkillUseCases},
};

#[derive(Clone)]
pub(crate) struct LayerSkillRouteState {
    pub skill_use_cases: Arc<SkillUseCases>,
    pub workflow: Arc<WorkflowServices>,
}

impl FromRef<AppState> for LayerSkillRouteState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            skill_use_cases: state.skill_use_cases.clone(),
            workflow: state.workflow.clone(),
        }
    }
}

pub fn router() -> Router<AppState> {
    router_for::<AppState>()
}

pub(crate) fn router_for<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    LayerSkillRouteState: FromRef<S>,
{
    Router::new()
        // JSON API
        .route(
            "/api/companies/{company_id}/departments/{department_id}/skills",
            get(api_list_department_skills).post(api_attach_department_skill),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}/skills/order",
            put(api_reorder_department_skills),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}/skills/{attachment_id}",
            delete(api_detach_department_skill),
        )
        .route(
            "/api/companies/{company_id}/channels/{channel_id}/skills",
            get(api_list_desk_skills).post(api_attach_desk_skill),
        )
        .route(
            "/api/companies/{company_id}/channels/{channel_id}/skills/order",
            put(api_reorder_desk_skills),
        )
        .route(
            "/api/companies/{company_id}/channels/{channel_id}/skills/{attachment_id}",
            delete(api_detach_desk_skill),
        )
        .route(
            "/api/companies/{company_id}/workflows/{workflow_id}/skills",
            get(api_list_workflow_skills).post(api_attach_workflow_skill),
        )
        .route(
            "/api/companies/{company_id}/workflows/{workflow_id}/skills/order",
            put(api_reorder_workflow_skills),
        )
        .route(
            "/api/companies/{company_id}/workflows/{workflow_id}/skills/{attachment_id}",
            delete(api_detach_workflow_skill),
        )
        // HTMX UI fragments
        .route(
            "/ui/departments/{department_id}/skills",
            get(ui_department_skills).post(ui_attach_department_skill),
        )
        .route(
            "/ui/departments/{department_id}/skills/{attachment_id}/move",
            post(ui_move_department_skill),
        )
        .route(
            "/ui/departments/{department_id}/skills/{attachment_id}/detach",
            post(ui_detach_department_skill),
        )
        .route(
            "/ui/channels/{channel_id}/skills",
            get(ui_desk_skills).post(ui_attach_desk_skill),
        )
        .route(
            "/ui/channels/{channel_id}/skills/{attachment_id}/move",
            post(ui_move_desk_skill),
        )
        .route(
            "/ui/channels/{channel_id}/skills/{attachment_id}/detach",
            post(ui_detach_desk_skill),
        )
        .route(
            "/ui/workflows/{workflow_id}/skills",
            get(ui_workflow_skills).post(ui_attach_workflow_skill),
        )
        .route(
            "/ui/workflows/{workflow_id}/skills/{attachment_id}/move",
            post(ui_move_workflow_skill),
        )
        .route(
            "/ui/workflows/{workflow_id}/skills/{attachment_id}/detach",
            post(ui_detach_workflow_skill),
        )
}

#[derive(Deserialize)]
struct CompanyQuery {
    company_id: Uuid,
}

#[derive(Deserialize)]
struct AttachPayload {
    skill_id: Uuid,
}

#[derive(Deserialize)]
struct AttachStepPayload {
    step_key: String,
    skill_id: Uuid,
}

#[derive(Deserialize)]
struct ReorderPayload {
    attachment_ids: Vec<Uuid>,
}

#[derive(Deserialize)]
struct ReorderStepPayload {
    step_key: String,
    attachment_ids: Vec<Uuid>,
}

#[derive(Deserialize)]
struct StepKeyQuery {
    step_key: String,
}

#[derive(Deserialize)]
struct MoveForm {
    direction: String,
    #[serde(default)]
    step_key: Option<String>,
}

#[derive(Deserialize)]
struct DetachForm {
    #[serde(default)]
    step_key: Option<String>,
}

fn reorder_ids_by_direction(
    attachments: &[LayerSkillAttachment],
    attachment_id: Uuid,
    direction: &str,
) -> AppResult<Vec<Uuid>> {
    let mut ids: Vec<Uuid> = attachments.iter().map(|a| a.id).collect();
    let Some(pos) = ids.iter().position(|&id| id == attachment_id) else {
        return Err(AppError::NotFound(
            "Layer skill attachment not found.".into(),
        ));
    };
    match direction {
        "up" if pos > 0 => ids.swap(pos - 1, pos),
        "down" if pos + 1 < ids.len() => ids.swap(pos, pos + 1),
        "up" | "down" => {}
        _ => {
            return Err(AppError::BadRequest(
                "Direction must be 'up' or 'down'.".into(),
            ));
        }
    }
    Ok(ids)
}

// --- JSON API ---

async fn api_list_department_skills(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Vec<LayerSkillAttachment>>> {
    Ok(Json(
        state
            .skill_use_cases
            .list_layer_skills(
                user.id,
                company_id,
                LayerSkillTarget::Department { department_id },
            )
            .await?,
    ))
}

async fn api_attach_department_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<AttachPayload>,
) -> AppResult<(StatusCode, Json<AttachLayerSkillResult>)> {
    let attached = state
        .skill_use_cases
        .attach_layer_skill(
            user.id,
            company_id,
            LayerSkillTarget::Department { department_id },
            payload.skill_id,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(attached)))
}

async fn api_reorder_department_skills(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<ReorderPayload>,
) -> AppResult<Json<Vec<LayerSkillAttachment>>> {
    Ok(Json(
        state
            .skill_use_cases
            .reorder_layer_skills(
                user.id,
                company_id,
                LayerSkillTarget::Department { department_id },
                &payload.attachment_ids,
            )
            .await?,
    ))
}

async fn api_detach_department_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((company_id, department_id, attachment_id)): Path<(Uuid, Uuid, Uuid)>,
) -> AppResult<StatusCode> {
    state
        .skill_use_cases
        .detach_layer_skill(
            user.id,
            company_id,
            LayerSkillTarget::Department { department_id },
            attachment_id,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn api_list_desk_skills(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((company_id, channel_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Vec<LayerSkillAttachment>>> {
    Ok(Json(
        state
            .skill_use_cases
            .list_layer_skills(user.id, company_id, LayerSkillTarget::Desk { channel_id })
            .await?,
    ))
}

async fn api_attach_desk_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((company_id, channel_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<AttachPayload>,
) -> AppResult<(StatusCode, Json<AttachLayerSkillResult>)> {
    let attached = state
        .skill_use_cases
        .attach_layer_skill(
            user.id,
            company_id,
            LayerSkillTarget::Desk { channel_id },
            payload.skill_id,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(attached)))
}

async fn api_reorder_desk_skills(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((company_id, channel_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<ReorderPayload>,
) -> AppResult<Json<Vec<LayerSkillAttachment>>> {
    Ok(Json(
        state
            .skill_use_cases
            .reorder_layer_skills(
                user.id,
                company_id,
                LayerSkillTarget::Desk { channel_id },
                &payload.attachment_ids,
            )
            .await?,
    ))
}

async fn api_detach_desk_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((company_id, channel_id, attachment_id)): Path<(Uuid, Uuid, Uuid)>,
) -> AppResult<StatusCode> {
    state
        .skill_use_cases
        .detach_layer_skill(
            user.id,
            company_id,
            LayerSkillTarget::Desk { channel_id },
            attachment_id,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn api_list_workflow_skills(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((company_id, workflow_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Vec<LayerSkillAttachment>>> {
    Ok(Json(
        state
            .skill_use_cases
            .list_workflow_layer_skills(user.id, company_id, workflow_id)
            .await?,
    ))
}

async fn api_attach_workflow_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((company_id, workflow_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<AttachStepPayload>,
) -> AppResult<(StatusCode, Json<AttachLayerSkillResult>)> {
    let attached = state
        .skill_use_cases
        .attach_layer_skill(
            user.id,
            company_id,
            LayerSkillTarget::Step {
                workflow_id,
                step_key: payload.step_key,
            },
            payload.skill_id,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(attached)))
}

async fn api_reorder_workflow_skills(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((company_id, workflow_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<ReorderStepPayload>,
) -> AppResult<Json<Vec<LayerSkillAttachment>>> {
    Ok(Json(
        state
            .skill_use_cases
            .reorder_layer_skills(
                user.id,
                company_id,
                LayerSkillTarget::Step {
                    workflow_id,
                    step_key: payload.step_key,
                },
                &payload.attachment_ids,
            )
            .await?,
    ))
}

async fn api_detach_workflow_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((company_id, workflow_id, attachment_id)): Path<(Uuid, Uuid, Uuid)>,
    Query(query): Query<StepKeyQuery>,
) -> AppResult<StatusCode> {
    state
        .skill_use_cases
        .detach_layer_skill(
            user.id,
            company_id,
            LayerSkillTarget::Step {
                workflow_id,
                step_key: query.step_key,
            },
            attachment_id,
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// --- HTMX UI fragments ---

async fn render_department_skills(
    state: &LayerSkillRouteState,
    user_id: Uuid,
    company_id: Uuid,
    department_id: Uuid,
    status: Option<&str>,
    error: Option<&str>,
    warnings: &[LayerSkillWarning],
) -> AppResult<Html<String>> {
    let target = LayerSkillTarget::Department { department_id };
    let attachments = state
        .skill_use_cases
        .list_layer_skills(user_id, company_id, target.clone())
        .await?;
    let attachable = state
        .skill_use_cases
        .list_attachable_layer_skills(user_id, company_id, target)
        .await?;
    Ok(Html(pages::department_layer_skills_card(
        company_id,
        department_id,
        &attachments,
        &attachable,
        status,
        error,
        warnings,
    )))
}

async fn ui_department_skills(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path(department_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    render_department_skills(
        &state,
        user.id,
        query.company_id,
        department_id,
        None,
        None,
        &[],
    )
    .await
}

async fn ui_attach_department_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path(department_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<AttachPayload>,
) -> AppResult<Html<String>> {
    let (status, error, warnings) = match state
        .skill_use_cases
        .attach_layer_skill(
            user.id,
            query.company_id,
            LayerSkillTarget::Department { department_id },
            form.skill_id,
        )
        .await
    {
        Ok(result) => (Some("Department skill attached."), None, result.warnings),
        Err(AppError::BadRequest(msg) | AppError::Conflict(msg)) => (None, Some(msg), Vec::new()),
        Err(err) => return Err(err),
    };
    render_department_skills(
        &state,
        user.id,
        query.company_id,
        department_id,
        status,
        error.as_deref(),
        &warnings,
    )
    .await
}

async fn ui_move_department_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((department_id, attachment_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<MoveForm>,
) -> AppResult<Html<String>> {
    let target = LayerSkillTarget::Department { department_id };
    let attachments = state
        .skill_use_cases
        .list_layer_skills(user.id, query.company_id, target.clone())
        .await?;
    let outcome = match reorder_ids_by_direction(&attachments, attachment_id, &form.direction) {
        Ok(ordered) => state
            .skill_use_cases
            .reorder_layer_skills(user.id, query.company_id, target, &ordered)
            .await
            .map(|_| ()),
        Err(err) => Err(err),
    };
    let (status, error) = match outcome {
        Ok(()) => (Some("Department skill order updated."), None),
        Err(AppError::BadRequest(msg) | AppError::Conflict(msg)) => (None, Some(msg)),
        Err(err) => return Err(err),
    };
    render_department_skills(
        &state,
        user.id,
        query.company_id,
        department_id,
        status,
        error.as_deref(),
        &[],
    )
    .await
}

async fn ui_detach_department_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((department_id, attachment_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    state
        .skill_use_cases
        .detach_layer_skill(
            user.id,
            query.company_id,
            LayerSkillTarget::Department { department_id },
            attachment_id,
        )
        .await?;
    render_department_skills(
        &state,
        user.id,
        query.company_id,
        department_id,
        Some("Department skill detached."),
        None,
        &[],
    )
    .await
}

async fn render_desk_skills(
    state: &LayerSkillRouteState,
    user_id: Uuid,
    company_id: Uuid,
    channel_id: Uuid,
    status: Option<&str>,
    error: Option<&str>,
    warnings: &[LayerSkillWarning],
) -> AppResult<Html<String>> {
    let target = LayerSkillTarget::Desk { channel_id };
    let attachments = state
        .skill_use_cases
        .list_layer_skills(user_id, company_id, target.clone())
        .await?;
    let attachable = state
        .skill_use_cases
        .list_attachable_layer_skills(user_id, company_id, target)
        .await?;
    Ok(Html(pages::desk_layer_skills_card(
        company_id,
        channel_id,
        &attachments,
        &attachable,
        status,
        error,
        warnings,
    )))
}

async fn ui_desk_skills(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path(channel_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    render_desk_skills(
        &state,
        user.id,
        query.company_id,
        channel_id,
        None,
        None,
        &[],
    )
    .await
}

async fn ui_attach_desk_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path(channel_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<AttachPayload>,
) -> AppResult<Html<String>> {
    let (status, error, warnings) = match state
        .skill_use_cases
        .attach_layer_skill(
            user.id,
            query.company_id,
            LayerSkillTarget::Desk { channel_id },
            form.skill_id,
        )
        .await
    {
        Ok(result) => (Some("Desk skill attached."), None, result.warnings),
        Err(AppError::BadRequest(msg) | AppError::Conflict(msg)) => (None, Some(msg), Vec::new()),
        Err(err) => return Err(err),
    };
    render_desk_skills(
        &state,
        user.id,
        query.company_id,
        channel_id,
        status,
        error.as_deref(),
        &warnings,
    )
    .await
}

async fn ui_move_desk_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((channel_id, attachment_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<MoveForm>,
) -> AppResult<Html<String>> {
    let target = LayerSkillTarget::Desk { channel_id };
    let attachments = state
        .skill_use_cases
        .list_layer_skills(user.id, query.company_id, target.clone())
        .await?;
    let outcome = match reorder_ids_by_direction(&attachments, attachment_id, &form.direction) {
        Ok(ordered) => state
            .skill_use_cases
            .reorder_layer_skills(user.id, query.company_id, target, &ordered)
            .await
            .map(|_| ()),
        Err(err) => Err(err),
    };
    let (status, error) = match outcome {
        Ok(()) => (Some("Desk skill order updated."), None),
        Err(AppError::BadRequest(msg) | AppError::Conflict(msg)) => (None, Some(msg)),
        Err(err) => return Err(err),
    };
    render_desk_skills(
        &state,
        user.id,
        query.company_id,
        channel_id,
        status,
        error.as_deref(),
        &[],
    )
    .await
}

async fn ui_detach_desk_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((channel_id, attachment_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    state
        .skill_use_cases
        .detach_layer_skill(
            user.id,
            query.company_id,
            LayerSkillTarget::Desk { channel_id },
            attachment_id,
        )
        .await?;
    render_desk_skills(
        &state,
        user.id,
        query.company_id,
        channel_id,
        Some("Desk skill detached."),
        None,
        &[],
    )
    .await
}

async fn render_workflow_skills(
    state: &LayerSkillRouteState,
    user_id: Uuid,
    company_id: Uuid,
    workflow_id: Uuid,
    status: Option<&str>,
    error: Option<&str>,
    warnings: &[LayerSkillWarning],
) -> AppResult<Html<String>> {
    let attachments = state
        .skill_use_cases
        .list_workflow_layer_skills(user_id, company_id, workflow_id)
        .await?;
    let attachable = state
        .skill_use_cases
        .list_attachable_layer_skills(
            user_id,
            company_id,
            LayerSkillTarget::Step {
                workflow_id,
                step_key: "step".to_owned(),
            },
        )
        .await?;
    let active_steps = super::learning::active_workflow_model_steps(
        &state.workflow,
        company_id,
        WorkflowId::new(workflow_id),
        None,
    )
    .await?;
    Ok(Html(pages::workflow_layer_skills_card(
        company_id,
        workflow_id,
        &attachments,
        &attachable,
        &active_steps,
        status,
        error,
        warnings,
    )))
}

async fn ui_workflow_skills(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path(workflow_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    render_workflow_skills(
        &state,
        user.id,
        query.company_id,
        workflow_id,
        None,
        None,
        &[],
    )
    .await
}

async fn ui_attach_workflow_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path(workflow_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<AttachStepPayload>,
) -> AppResult<Html<String>> {
    let (status, error, warnings) = match state
        .skill_use_cases
        .attach_layer_skill(
            user.id,
            query.company_id,
            LayerSkillTarget::Step {
                workflow_id,
                step_key: form.step_key,
            },
            form.skill_id,
        )
        .await
    {
        Ok(res) => (Some("Step skill attached."), None, res.warnings),
        Err(AppError::BadRequest(msg) | AppError::Conflict(msg)) => (None, Some(msg), Vec::new()),
        Err(err) => return Err(err),
    };
    render_workflow_skills(
        &state,
        user.id,
        query.company_id,
        workflow_id,
        status,
        error.as_deref(),
        &warnings,
    )
    .await
}

async fn ui_move_workflow_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((workflow_id, attachment_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<MoveForm>,
) -> AppResult<Html<String>> {
    let step_key = form
        .step_key
        .ok_or_else(|| AppError::BadRequest("Step key is required.".into()))?;
    let target = LayerSkillTarget::Step {
        workflow_id,
        step_key,
    };
    let attachments = state
        .skill_use_cases
        .list_layer_skills(user.id, query.company_id, target.clone())
        .await?;
    let outcome = match reorder_ids_by_direction(&attachments, attachment_id, &form.direction) {
        Ok(ordered) => state
            .skill_use_cases
            .reorder_layer_skills(user.id, query.company_id, target, &ordered)
            .await
            .map(|_| ()),
        Err(err) => Err(err),
    };
    let (status, error) = match outcome {
        Ok(()) => (Some("Step skill order updated."), None),
        Err(AppError::BadRequest(msg) | AppError::Conflict(msg)) => (None, Some(msg)),
        Err(err) => return Err(err),
    };
    render_workflow_skills(
        &state,
        user.id,
        query.company_id,
        workflow_id,
        status,
        error.as_deref(),
        &[],
    )
    .await
}

async fn ui_detach_workflow_skill(
    State(state): State<LayerSkillRouteState>,
    user: AuthenticatedUser,
    Path((workflow_id, attachment_id)): Path<(Uuid, Uuid)>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<DetachForm>,
) -> AppResult<Html<String>> {
    let step_key = form
        .step_key
        .ok_or_else(|| AppError::BadRequest("Step key is required.".into()))?;
    state
        .skill_use_cases
        .detach_layer_skill(
            user.id,
            query.company_id,
            LayerSkillTarget::Step {
                workflow_id,
                step_key,
            },
            attachment_id,
        )
        .await?;
    render_workflow_skills(
        &state,
        user.id,
        query.company_id,
        workflow_id,
        Some("Step skill detached."),
        None,
        &[],
    )
    .await
}
