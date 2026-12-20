//! JSON API and HTMX UI endpoints for feedback learnings and learning modes
//! (`plan/.archive/feedback-learning` 01 Batch D).
mod api;
mod ui;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::{
    Router,
    extract::FromRef,
    routing::{get, post, put},
};
use uuid::Uuid;

use crate::{
    adapters::http::app_state::AppState,
    app_error::AppResult,
    application::{
        learning::LearningUseCases,
        workflow::authoring::{ModelStepDescriptor, extract_model_step_labels_from_str},
    },
    domain::workflow::{CompanyId, WorkflowId},
    infra::workflow::WorkflowServices,
    use_cases::skill::SkillUseCases,
};

#[derive(Clone)]
pub(crate) struct LearningRouteState {
    pub learning_use_cases: Arc<LearningUseCases>,
    pub skill_use_cases: Arc<SkillUseCases>,
    pub workflow: Arc<WorkflowServices>,
}

impl FromRef<AppState> for LearningRouteState {
    fn from_ref(state: &AppState) -> Self {
        Self {
            learning_use_cases: state.learning_use_cases.clone(),
            skill_use_cases: state.skill_use_cases.clone(),
            workflow: state.workflow.clone(),
        }
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
enum HistoryScope {
    Department,
    Desk,
    Workflow,
}

#[derive(serde::Deserialize)]
struct HistoryQuery {
    company_id: Option<uuid::Uuid>,
    scope: HistoryScope,
    owner_id: uuid::Uuid,
    before: Option<chrono::DateTime<chrono::Utc>>,
    before_id: Option<uuid::Uuid>,
}

impl HistoryQuery {
    fn scope(&self) -> crate::application::learning::LearningOwnerScope {
        use crate::application::learning::LearningOwnerScope;
        match self.scope {
            HistoryScope::Department => LearningOwnerScope::Department(
                crate::entities::department::DepartmentId::new(self.owner_id),
            ),
            HistoryScope::Desk => LearningOwnerScope::Desk(self.owner_id),
            HistoryScope::Workflow => LearningOwnerScope::Workflow(
                crate::domain::workflow::WorkflowId::new(self.owner_id),
            ),
        }
    }

    fn cursor(
        &self,
    ) -> crate::app_error::AppResult<Option<crate::application::learning::LearningHistoryCursor>>
    {
        match (self.before, self.before_id) {
            (None, None) => Ok(None),
            (Some(retired_at), Some(id)) => {
                Ok(Some(crate::application::learning::LearningHistoryCursor {
                    retired_at,
                    id,
                }))
            }
            _ => Err(crate::app_error::AppError::BadRequest(
                "Incomplete retired learning history cursor.".into(),
            )),
        }
    }
}

pub(crate) const UI_WRITE_ROUTES: [&str; 17] = [
    "/ui/departments/{department_id}/learning-mode",
    "/ui/departments/{department_id}/learning-pass",
    "/ui/departments/{department_id}/learnings",
    "/ui/departments/{department_id}/learnings/{learning_id}/supersede",
    "/ui/departments/{department_id}/learnings/{learning_id}/retire",
    "/ui/channels/{channel_id}/learning-mode",
    "/ui/channels/{channel_id}/learnings",
    "/ui/channels/{channel_id}/learnings/{learning_id}/supersede",
    "/ui/channels/{channel_id}/learnings/{learning_id}/retire",
    "/ui/workflows/{workflow_id}/learnings",
    "/ui/workflows/{workflow_id}/learnings/{learning_id}/supersede",
    "/ui/workflows/{workflow_id}/learnings/{learning_id}/retire",
    "/ui/departments/{department_id}/learnings/fold",
    "/ui/channels/{channel_id}/learnings/fold",
    "/ui/workflows/{workflow_id}/learnings/fold",
    "/ui/workflows/{workflow_id}/learnings/orphans/move",
    "/ui/workflows/{workflow_id}/learnings/orphans/retire",
];

pub fn router() -> Router<AppState> {
    router_for::<AppState>()
}

pub(crate) fn router_for<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    LearningRouteState: FromRef<S>,
{
    Router::new()
        // JSON API
        .route(
            "/api/companies/{company_id}/departments/{department_id}/learnings",
            get(api::list_department_learnings_json).post(api::add_department_learning_json),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}/learning-mode",
            put(api::set_department_mode_json),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}/learning-pass",
            put(api::configure_learning_pass_json),
        )
        .route(
            "/api/companies/{company_id}/channels/{channel_id}/learnings",
            get(api::list_desk_learnings_json).post(api::add_desk_learning_json),
        )
        .route(
            "/api/companies/{company_id}/channels/{channel_id}/learning-mode",
            put(api::set_desk_mode_json),
        )
        .route(
            "/api/companies/{company_id}/workflows/{workflow_id}/learnings",
            get(api::list_workflow_learnings_json).post(api::add_workflow_learning_json),
        )
        .route(
            "/api/companies/{company_id}/learnings/{learning_id}/supersede",
            post(api::supersede_learning_json),
        )
        .route(
            "/api/companies/{company_id}/learnings/{learning_id}/retire",
            post(api::retire_learning_json),
        )
        .route(
            "/api/companies/{company_id}/learnings/fold",
            post(api::fold_learnings_json),
        )
        .route(
            "/api/companies/{company_id}/learnings/{learning_id}/usage",
            get(api::learning_usage_json),
        )
        .route(
            "/api/companies/{company_id}/skills/{skill_id}/revisions/{revision_id}/usage",
            get(api::skill_revision_usage_json),
        )
        .route(
            "/api/companies/{company_id}/learnings/history",
            get(api::retired_history_json),
        )
        .route("/ui/learnings/history", get(ui::ui_retired_history))
        // UI HTMX endpoints (department workspace, desk settings, workflow page)
        .route(
            "/ui/learnings/{learning_id}/usage",
            get(ui::ui_learning_usage),
        )
        .route(
            "/ui/departments/{department_id}/learnings/panel",
            get(ui::ui_department_learning_panel),
        )
        .route(UI_WRITE_ROUTES[0], post(ui::ui_set_department_mode))
        .route(UI_WRITE_ROUTES[1], post(ui::ui_configure_learning_pass))
        .route(UI_WRITE_ROUTES[2], post(ui::ui_add_department_learning))
        .route(
            UI_WRITE_ROUTES[3],
            post(ui::ui_supersede_department_learning),
        )
        .route(UI_WRITE_ROUTES[4], post(ui::ui_retire_department_learning))
        .route(
            UI_WRITE_ROUTES[12],
            get(ui::ui_department_fold_form).post(ui::ui_fold_department_learnings),
        )
        .route(
            "/ui/channels/{channel_id}/learning",
            get(ui::ui_desk_learning_card),
        )
        .route(UI_WRITE_ROUTES[5], post(ui::ui_set_desk_mode))
        .route(UI_WRITE_ROUTES[6], post(ui::ui_add_desk_learning))
        .route(UI_WRITE_ROUTES[7], post(ui::ui_supersede_desk_learning))
        .route(UI_WRITE_ROUTES[8], post(ui::ui_retire_desk_learning))
        .route(
            UI_WRITE_ROUTES[13],
            get(ui::ui_desk_fold_form).post(ui::ui_fold_desk_learnings),
        )
        .route(
            "/ui/workflows/{workflow_id}/learnings/panel",
            get(ui::ui_workflow_learning_panel),
        )
        .route(UI_WRITE_ROUTES[9], post(ui::ui_add_workflow_learning))
        .route(
            UI_WRITE_ROUTES[10],
            post(ui::ui_supersede_workflow_learning),
        )
        .route(UI_WRITE_ROUTES[11], post(ui::ui_retire_workflow_learning))
        .route(
            UI_WRITE_ROUTES[14],
            get(ui::ui_workflow_fold_form).post(ui::ui_fold_workflow_learnings),
        )
        .route(UI_WRITE_ROUTES[15], post(ui::ui_move_workflow_orphans))
        .route(UI_WRITE_ROUTES[16], post(ui::ui_retire_workflow_orphans))
}

pub(super) fn learning_uc(state: &LearningRouteState) -> &Arc<LearningUseCases> {
    &state.learning_use_cases
}

/// Extracts model step descriptors (including classifier/decision labels) from a workflow's
/// active version (latest published version if present, else current draft source).
pub(crate) async fn active_workflow_model_step_descriptors(
    engine: &crate::infra::workflow::WorkflowServices,
    company_id: Uuid,
    workflow_id: WorkflowId,
    draft_source: Option<&str>,
) -> AppResult<BTreeMap<String, ModelStepDescriptor>> {
    let company = CompanyId::new(company_id);
    if let Some(def) = engine.reads().definition(company, workflow_id).await? {
        if let Some(latest) = def.versions.first()
            && let Some(detail) = engine
                .authoring_reads()
                .version_source(company, workflow_id, latest.version)
                .await?
        {
            return Ok(extract_model_step_labels_from_str(&detail.source));
        }
        return Ok(extract_model_step_labels_from_str(&def.source));
    }
    Ok(draft_source
        .map(extract_model_step_labels_from_str)
        .unwrap_or_default())
}

/// Extracts model step keys from a workflow's active version (latest published version if
/// present, else current draft source) for orphan detection (`FBL-P01-B1-G1` S2).
pub(crate) async fn active_workflow_model_steps(
    engine: &crate::infra::workflow::WorkflowServices,
    company_id: Uuid,
    workflow_id: WorkflowId,
    draft_source: Option<&str>,
) -> AppResult<BTreeSet<String>> {
    Ok(
        active_workflow_model_step_descriptors(engine, company_id, workflow_id, draft_source)
            .await?
            .into_keys()
            .collect(),
    )
}

#[cfg(test)]
#[path = "../learning_tests.rs"]
mod tests;
