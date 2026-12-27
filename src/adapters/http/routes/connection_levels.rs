//! Level-only endpoints keep trust classification separate from credentials and catalog edits.
use crate::{
    adapters::http::{app_state::AppState, auth::AuthenticatedUser, pages},
    app_error::{AppError, AppResult},
    application::workflow::connection_level::ConnectionLevelCommand,
    application::workflow::{WorkflowActor, http::HttpConnection},
    domain::workflow::CompanyId,
    entities::access_level::AccessLevel,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post, put},
};
use axum_extra::extract::Form;
use serde::Deserialize;
use uuid::Uuid;

#[derive(Clone)]
pub(super) struct ConnectionServices {
    pub(super) workflow: std::sync::Arc<crate::infra::workflow::WorkflowServices>,
    pub(super) mcp_use_cases: std::sync::Arc<crate::use_cases::mcp::McpUseCases>,
}
impl axum::extract::FromRef<AppState> for ConnectionServices {
    fn from_ref(state: &AppState) -> Self {
        Self {
            workflow: state.workflow.clone(),
            mcp_use_cases: state.mcp_use_cases.clone(),
        }
    }
}

pub(super) fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    ConnectionServices: axum::extract::FromRef<S>,
{
    Router::new()
        .route(
            "/api/companies/{company}/http-connections",
            get(http_list)
                .post(authoring::create)
                .layer(DefaultBodyLimit::max(65_536)),
        )
        .route(
            "/api/companies/{company}/http-connections/{id}/operations",
            post(authoring::register).layer(DefaultBodyLimit::max(65_536)),
        )
        .route(
            "/api/companies/{company}/http-connections/{id}",
            get(http_get),
        )
        .route(
            "/api/companies/{company}/http-connections/{id}/access-level",
            put(http_set),
        )
        .route(
            "/api/companies/{company}/http-connections/{id}/slug",
            put(authoring::rename_slug),
        )
        .route(
            "/api/companies/{company}/http-connections/{id}/move",
            post(http_move),
        )
        .route(
            "/api/companies/{company}/mcp-connections/{id}/access-level",
            put(mcp_set),
        )
        .route(
            "/ui/companies/{company}/http-connections",
            get(http_catalog).post(http_create_form),
        )
        .route(
            "/ui/companies/{company}/http-connections/{id}",
            get(http_detail),
        )
        .route(
            "/ui/companies/{company}/http-connections/{id}/slug",
            post(http_rename_slug_form),
        )
        .route(
            "/ui/companies/{company}/http-connections/{id}/access-level",
            post(http_save),
        )
        .route(
            "/ui/companies/{company}/http-connections/{id}/move",
            post(http_move_form),
        )
        .route(
            "/ui/companies/{company}/mcp-connections/{id}/access-level",
            post(mcp_save),
        )
        .layer(DefaultBodyLimit::max(4096))
}
mod authoring;
#[derive(Deserialize)]
struct ConnectionPath {
    company: Uuid,
    id: Uuid,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LevelDraft {
    expected_revision: i64,
    access_level: i16,
}
impl LevelDraft {
    fn command(&self, user: Uuid, company: Uuid, id: Uuid) -> AppResult<ConnectionLevelCommand> {
        Ok(ConnectionLevelCommand {
            company: CompanyId::new(company),
            actor: WorkflowActor::authenticated(user)?,
            connection: id,
            expected_revision: self.expected_revision,
            access_level: AccessLevel::try_from(self.access_level)
                .map_err(|e| AppError::BadRequest(e.into()))?,
        })
    }
}
fn missing() -> AppError {
    AppError::NotFound("Company connection".into())
}
fn feedback_with(ok_message: &str, result: AppResult<()>) -> String {
    match result {
        Ok(()) => ok_message.into(),
        Err(
            AppError::BadRequest(message)
            | AppError::Conflict(message)
            | AppError::Forbidden(message),
        ) => message,
        Err(_) => "Connection could not be updated. Reload and try again.".into(),
    }
}
fn feedback(result: AppResult<()>) -> String {
    feedback_with("Access level saved.", result)
}
fn form_error_status(error: &AppError) -> StatusCode {
    match error {
        AppError::BadRequest(_) => StatusCode::BAD_REQUEST,
        AppError::Conflict(_) => StatusCode::CONFLICT,
        AppError::Forbidden(_) => StatusCode::FORBIDDEN,
        AppError::NotFound(_) => StatusCode::NOT_FOUND,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}
async fn http_list(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(company): Path<Uuid>,
) -> AppResult<Json<Vec<HttpConnection>>> {
    Ok(Json(
        s.workflow
            .http_connections()
            .list_http(
                CompanyId::new(company),
                WorkflowActor::authenticated(user.id)?,
            )
            .await?,
    ))
}
async fn http_get(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(ConnectionPath { company, id }): Path<ConnectionPath>,
) -> AppResult<Json<HttpConnection>> {
    let rows = s
        .workflow
        .http_connections()
        .list_http(
            CompanyId::new(company),
            WorkflowActor::authenticated(user.id)?,
        )
        .await?;
    Ok(Json(
        rows.into_iter().find(|c| c.id == id).ok_or_else(missing)?,
    ))
}
async fn http_set(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(ConnectionPath { company, id }): Path<ConnectionPath>,
    Json(draft): Json<LevelDraft>,
) -> AppResult<Json<HttpConnection>> {
    Ok(Json(
        s.workflow
            .http_connections()
            .set_http_level(draft.command(user.id, company, id)?)
            .await?,
    ))
}
async fn mcp_set(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(ConnectionPath { company, id }): Path<ConnectionPath>,
    Json(draft): Json<LevelDraft>,
) -> AppResult<Json<crate::entities::mcp::CompanyMcpConnection>> {
    Ok(Json(
        s.mcp_use_cases
            .set_level(draft.command(user.id, company, id)?)
            .await?,
    ))
}
async fn http_catalog(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(company): Path<Uuid>,
) -> AppResult<Html<String>> {
    let rows = s
        .workflow
        .http_connections()
        .list_http(
            CompanyId::new(company),
            WorkflowActor::authenticated(user.id)?,
        )
        .await?;
    let (units, default_unit) = s.mcp_use_cases.unit_choices(user.id, company).await?;
    let unit_field = pages::unit_picker(&units, default_unit);
    Ok(Html(pages::mcp::shell(
        "HTTP connections",
        &s.mcp_use_cases.connection_company(user.id, company).await?,
        &pages::connection_levels::http_catalog(
            company,
            &rows,
            &pages::connection_levels::HttpConnectionDraft::default(),
            &unit_field,
        ),
        None,
    )))
}
async fn http_create_form(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(company): Path<Uuid>,
    Form(draft): Form<pages::connection_levels::HttpConnectionDraft>,
) -> AppResult<Response> {
    let rows = s
        .workflow
        .http_connections()
        .list_http(
            CompanyId::new(company),
            WorkflowActor::authenticated(user.id)?,
        )
        .await?;
    let result = async {
        let origin = crate::application::workflow::http::HttpOrigin::parse(draft.origin.trim())?;
        let slug = if draft.slug.trim().is_empty() {
            crate::entities::value_objects::HttpConnectionSlug::suggest_from_origin(origin.as_str())
        } else {
            crate::entities::value_objects::HttpConnectionSlug::parse(&draft.slug)
                .map_err(AppError::BadRequest)?
        };
        let unit = super::skill_library::form_unit(draft.unit_id.as_deref())?
            .map(crate::entities::department::DepartmentId::new);
        s.workflow
            .http_connections()
            .create_http(
                CompanyId::new(company),
                WorkflowActor::authenticated(user.id)?,
                unit,
                crate::application::workflow::http::HttpConnectionWrite {
                    slug,
                    origin,
                    bearer: draft.bearer.is_some(),
                },
            )
            .await
    }
    .await;
    match result {
        Ok(connection) => Ok(Redirect::to(&format!(
            "/ui/companies/{company}/http-connections/{}",
            connection.id
        ))
        .into_response()),
        Err(error) => {
            let status = form_error_status(&error);
            let message = feedback_with("", Err(error));
            let (units, _) = s.mcp_use_cases.unit_choices(user.id, company).await?;
            let unit_field = pages::unit_picker(
                &units,
                super::skill_library::form_unit(draft.unit_id.as_deref())
                    .ok()
                    .flatten(),
            );
            Ok((
                status,
                Html(pages::mcp::shell(
                    "HTTP connections",
                    &s.mcp_use_cases.connection_company(user.id, company).await?,
                    &pages::connection_levels::http_catalog(company, &rows, &draft, &unit_field),
                    Some(&message),
                )),
            )
                .into_response())
        }
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SlugDraft {
    expected_revision: i64,
    slug: String,
}
async fn http_rename_slug_form(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(ConnectionPath { company, id }): Path<ConnectionPath>,
    Form(draft): Form<SlugDraft>,
) -> AppResult<Response> {
    let rows = s
        .workflow
        .http_connections()
        .list_http(
            CompanyId::new(company),
            WorkflowActor::authenticated(user.id)?,
        )
        .await?;
    if !rows.iter().any(|c| c.id == id) {
        return Err(missing());
    }
    let result = async {
        let slug = crate::entities::value_objects::HttpConnectionSlug::parse(&draft.slug)
            .map_err(AppError::BadRequest)?;
        s.workflow
            .http_connections()
            .rename_http_slug(
                CompanyId::new(company),
                WorkflowActor::authenticated(user.id)?,
                id,
                draft.expected_revision,
                slug,
            )
            .await
            .map(|_| ())
    }
    .await;
    let status = result
        .as_ref()
        .err()
        .map(form_error_status)
        .unwrap_or(StatusCode::OK);
    let draft_slug = result.is_err().then_some(draft.slug.as_str());
    let message = feedback_with("Slug saved.", result);
    let page = http_detail_page(&s, user.id, company, id, None, draft_slug, Some(&message)).await?;
    Ok((status, page).into_response())
}
async fn http_detail(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(ConnectionPath { company, id }): Path<ConnectionPath>,
) -> AppResult<Html<String>> {
    http_detail_page(&s, user.id, company, id, None, None, None).await
}
/// The connection's level form and unit (Plan07), for whoever manages its unit.
async fn http_detail_page(
    s: &ConnectionServices,
    user: Uuid,
    company: Uuid,
    id: Uuid,
    requested: Option<i16>,
    draft_slug: Option<&str>,
    message: Option<&str>,
) -> AppResult<Html<String>> {
    let rows = s
        .workflow
        .http_connections()
        .list_http(CompanyId::new(company), WorkflowActor::authenticated(user)?)
        .await?;
    let current = rows.into_iter().find(|c| c.id == id).ok_or_else(missing)?;
    // MCP and HTTP connections share the level ceiling and the unit choices.
    let actor = s.mcp_use_cases.level_actor(user, company).await?;
    let (units, _) = s.mcp_use_cases.unit_choices(user, company).await?;
    let unit_move = pages::unit_move_form(
        &format!("/ui/companies/{company}/http-connections/{id}/move"),
        None,
        &units,
        Some(current.unit_id),
    );
    Ok(Html(pages::mcp::shell(
        "HTTP connection",
        &s.mcp_use_cases.connection_company(user, company).await?,
        &format!(
            "{}{unit_move}",
            pages::connection_levels::http_detail(&current, actor, requested, draft_slug)
        ),
        message,
    )))
}
#[derive(Deserialize)]
struct UnitPick {
    unit_id: Uuid,
}
/// Move a connection to another unit the person manages (Plan07 01B.4).
async fn http_move(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(ConnectionPath { company, id }): Path<ConnectionPath>,
    Json(target): Json<crate::adapters::http::routes::unit_resources::UnitTarget>,
) -> AppResult<Json<serde_json::Value>> {
    let moved = s
        .workflow
        .http_connections()
        .move_http(
            CompanyId::new(company),
            WorkflowActor::authenticated(user.id)?,
            id,
            crate::entities::department::DepartmentId::new(target.unit_id),
        )
        .await?;
    Ok(Json(
        crate::adapters::http::routes::unit_resources::moved_json(&moved),
    ))
}
async fn http_move_form(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(ConnectionPath { company, id }): Path<ConnectionPath>,
    Form(pick): Form<UnitPick>,
) -> AppResult<Html<String>> {
    let moved = s
        .workflow
        .http_connections()
        .move_http(
            CompanyId::new(company),
            WorkflowActor::authenticated(user.id)?,
            id,
            crate::entities::department::DepartmentId::new(pick.unit_id),
        )
        .await?;
    let notice = pages::moved_notice(&moved);
    http_detail_page(&s, user.id, company, id, None, None, Some(&notice)).await
}
async fn http_save(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(ConnectionPath { company, id }): Path<ConnectionPath>,
    Form(draft): Form<LevelDraft>,
) -> AppResult<Html<String>> {
    // Scope the real resource before even rendering a malformed/failed submission.
    let rows = s
        .workflow
        .http_connections()
        .list_http(
            CompanyId::new(company),
            WorkflowActor::authenticated(user.id)?,
        )
        .await?;
    if !rows.iter().any(|c| c.id == id) {
        return Err(missing());
    }
    let result = async {
        s.workflow
            .http_connections()
            .set_http_level(draft.command(user.id, company, id)?)
            .await
            .map(|_| ())
    }
    .await;
    let message = feedback(result);
    http_detail_page(
        &s,
        user.id,
        company,
        id,
        Some(draft.access_level),
        None,
        Some(&message),
    )
    .await
}
async fn mcp_save(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(ConnectionPath { company, id }): Path<ConnectionPath>,
    Form(draft): Form<LevelDraft>,
) -> AppResult<Html<String>> {
    s.mcp_use_cases.get(user.id, company, id).await?;
    let result = async {
        s.mcp_use_cases
            .set_level(draft.command(user.id, company, id)?)
            .await
            .map(|_| ())
    }
    .await;
    let message = feedback(result);
    let current = s.mcp_use_cases.get(user.id, company, id).await?;
    let actor = s.mcp_use_cases.level_actor(user.id, company).await?;
    let form = pages::connection_levels::level_form(
        &format!("/ui/companies/{company}/mcp-connections/{id}/access-level"),
        current.revision,
        current.access_level,
        actor,
        Some(draft.access_level),
    );
    let (units, _) = s.mcp_use_cases.unit_choices(user.id, company).await?;
    let unit_move = pages::unit_move_form(
        &format!("/ui/companies/{company}/mcp-connections/{id}/move"),
        None,
        &units,
        current.unit_id,
    );
    let context = s.mcp_use_cases.connection_company(user.id, company).await?;
    let body = format!(
        "{}{unit_move}{}",
        pages::mcp::detail(
            company,
            context.kind,
            &current,
            &pages::mcp::DefinitionDraft::stored(&current)
        ),
        form
    );
    Ok(Html(pages::mcp::shell(
        "MCP server",
        &context,
        &body,
        Some(&message),
    )))
}

#[cfg(test)]
#[path = "connection_level_tests.rs"]
mod tests;
