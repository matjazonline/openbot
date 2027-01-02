//! JSON API for departments, their members and their roles (01-departments). Managing takes an
//! owner or admin; a plain member lists and reads only the departments they belong to or hold a
//! role in, and every write refuses them as if the department did not exist.
use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post, put},
};
use serde::{Deserialize, Deserializer, Serialize};
use uuid::Uuid;

use crate::{
    adapters::http::{app_state::AppState, auth::AuthenticatedUser},
    app_error::{AppError, AppResult},
    application::blueprint::{BlueprintUseCases, Encoding},
    application::ports::department::{DepartmentEdit, DepartmentWrite},
    entities::{
        department::{Department, DepartmentIcon, DepartmentId, DepartmentRole},
        transport::PrincipalId,
    },
    use_cases::department::DepartmentUseCases,
};

pub fn router() -> Router<AppState> {
    router_for()
}

fn router_for<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<BlueprintUseCases>: axum::extract::FromRef<S>,
    Arc<DepartmentUseCases>: axum::extract::FromRef<S>,
{
    Router::new()
        .route(
            "/api/companies/{company_id}/departments",
            get(list_departments_json).post(create_department_json),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}",
            get(get_department_json)
                .patch(update_department_json)
                .delete(delete_department_json),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}/rollup",
            get(goal_rollup_json),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}/blueprint",
            get(export_blueprint),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}/blueprint/plan",
            // 02D.1: bounded at the document bound before parsing.
            post(plan_blueprint).layer(axum::extract::DefaultBodyLimit::max(
                crate::application::blueprint::parse::MAX_DOCUMENT_BYTES,
            )),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}/blueprint/apply",
            // The document travels as a JSON string; its own bound applies when it is parsed.
            post(apply_blueprint).layer(axum::extract::DefaultBodyLimit::max(APPLY_BODY_BYTES)),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}/archive",
            post(archive_department_json),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}/restore",
            post(restore_department_json),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}/members/{principal_id}",
            put(add_member_json).delete(remove_member_json),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}/roles/{role}/{principal_id}",
            put(assign_role_json).delete(clear_role_json),
        )
}

#[derive(Debug, Deserialize)]
pub struct DepartmentCreatePayload {
    pub name: String,
    /// Derived from the name when omitted, as a channel's is.
    pub slug: Option<String>,
    pub description: Option<String>,
    pub charter: Option<String>,
    pub parent_id: Option<Uuid>,
    /// One of the fixed choices; `team` when omitted. An unknown choice is refused.
    pub icon: Option<DepartmentIcon>,
    /// The principal to hold the `lead` role from the start.
    pub lead: Option<Uuid>,
    pub escalation: Option<crate::entities::workflow_escalation::EscalationPolicy>,
    /// `goal` makes a goal unit (Plan08 03A); absent means standing.
    #[serde(default)]
    pub kind: crate::entities::department::DepartmentKind,
    /// A goal's target date, `YYYY-MM-DD`.
    pub target_date: Option<chrono::NaiveDate>,
    /// A goal's sponsors, in order; the first one decides.
    #[serde(default)]
    pub sponsors: Vec<Uuid>,
}

impl DepartmentCreatePayload {
    /// The goal part of a create: only a goal takes a target date or sponsors.
    fn goal(&self) -> AppResult<Option<crate::application::ports::department::GoalWrite>> {
        use crate::entities::department::DepartmentKind;
        match self.kind {
            DepartmentKind::Goal => Ok(Some(crate::application::ports::department::GoalWrite {
                target_date: self.target_date,
                sponsors: self.sponsors.iter().copied().map(PrincipalId::new).collect(),
            })),
            DepartmentKind::Standing if self.target_date.is_some() || !self.sponsors.is_empty() => {
                Err(AppError::BadRequest(
                    "department.target_date_goal_only: only a goal takes a target date or sponsors."
                        .into(),
                ))
            }
            DepartmentKind::Standing => Ok(None),
        }
    }
}

/// Only the fields present change. `null` clears an optional field; for `parent_id` it makes the
/// department a root.
#[derive(Debug, Default, Deserialize)]
pub struct DepartmentUpdatePayload {
    pub name: Option<String>,
    pub slug: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub description: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub charter: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub parent_id: Option<Option<Uuid>>,
    #[serde(default, deserialize_with = "present")]
    pub escalation: Option<Option<crate::entities::workflow_escalation::EscalationPolicy>>,
    pub kind: Option<crate::entities::department::DepartmentKind>,
    #[serde(default, deserialize_with = "present")]
    pub target_date: Option<Option<chrono::NaiveDate>>,
    /// Every department has one; it cannot be cleared.
    pub icon: Option<DepartmentIcon>,
}

/// A field that is present, even as `null`, is `Some`; an absent one stays `None` via `default`.
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Serialize)]
struct DepartmentResponse {
    success: bool,
    department: Department,
}

fn role_from_path(role: &str) -> AppResult<DepartmentRole> {
    role.parse().map_err(
        |error: crate::entities::department::InvalidDepartmentRole| {
            AppError::BadRequest(error.to_string())
        },
    )
}

/// `?include_archived=true` lists archived departments too (Plan08 02A.5).
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    #[serde(default)]
    include_archived: bool,
}

async fn list_departments_json(
    State(departments): State<Arc<DepartmentUseCases>>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
    Query(query): Query<ListQuery>,
) -> AppResult<impl IntoResponse> {
    use crate::entities::department::ArchivedUnits;
    let archived = match query.include_archived {
        true => ArchivedUnits::Include,
        false => ArchivedUnits::Exclude,
    };
    let list = departments
        .visible_departments(user.id, company_id, archived)
        .await?;
    Ok((StatusCode::OK, Json(list)))
}

async fn create_department_json(
    State(departments): State<Arc<DepartmentUseCases>>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
    Json(payload): Json<DepartmentCreatePayload>,
) -> AppResult<impl IntoResponse> {
    let slug = payload
        .slug
        .as_deref()
        .map(str::trim)
        .filter(|slug| !slug.is_empty())
        .map(String::from)
        .unwrap_or_else(|| crate::adapters::http::routes::channel::slugify(&payload.name));
    let goal = payload.goal()?;
    let write = DepartmentWrite {
        goal,
        name: payload.name,
        slug,
        description: payload.description,
        charter: payload.charter,
        parent_id: payload.parent_id.map(DepartmentId::new),
        icon: payload.icon,
        created_by: None,
        escalation: payload.escalation,
    };
    let department = departments
        .create_department(
            user.id,
            company_id,
            write,
            payload.lead.map(PrincipalId::new),
        )
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(DepartmentResponse {
            success: true,
            department,
        }),
    ))
}

async fn get_department_json(
    State(departments): State<Arc<DepartmentUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
) -> AppResult<impl IntoResponse> {
    let detail = departments
        .visible_department(user.id, company_id, DepartmentId::new(department_id))
        .await?;
    Ok((StatusCode::OK, Json(detail)))
}

/// A goal's status (Plan08 03D.3): the same rollup the goal's page shows.
async fn goal_rollup_json(
    State(departments): State<Arc<DepartmentUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
) -> AppResult<impl IntoResponse> {
    let rollup = departments
        .goal_rollup(user.id, company_id, DepartmentId::new(department_id))
        .await?;
    Ok((StatusCode::OK, Json(rollup)))
}

/// Whether the request asks for YAML (`Accept: application/yaml`); JSON otherwise.
fn wants_yaml(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get_all(axum::http::header::ACCEPT)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .any(|range| {
            range
                .split(';')
                .next()
                .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/yaml"))
        })
}

/// Plan 10, 01D: the unit's blueprint, for a person who manages it; anyone else gets `404`.
async fn export_blueprint(
    State(blueprints): State<Arc<BlueprintUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
    headers: axum::http::HeaderMap,
) -> AppResult<axum::response::Response> {
    let (encoding, content_type) = if wants_yaml(&headers) {
        (Encoding::Yaml, "application/yaml")
    } else {
        (Encoding::Json, "application/json")
    };
    let bytes = blueprints
        .export_unit(
            user.id,
            company_id,
            DepartmentId::new(department_id),
            encoding,
        )
        .await?;
    Ok((
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, content_type)],
        bytes,
    )
        .into_response())
}

/// Whether the body is YAML (`Content-Type: application/yaml`); JSON otherwise.
fn sends_yaml(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/yaml"))
}

/// Plan 10, 02D: the plan of a document against the unit, for a person who manages it; anyone
/// else gets `404`. Read-only.
async fn plan_blueprint(
    State(blueprints): State<Arc<BlueprintUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> AppResult<impl IntoResponse> {
    let encoding = if sends_yaml(&headers) {
        Encoding::Yaml
    } else {
        Encoding::Json
    };
    let preview = blueprints
        .preview(
            user.id,
            company_id,
            DepartmentId::new(department_id),
            &body,
            encoding,
        )
        .await?;
    Ok(Json(preview))
}

/// The apply body bound: a document at its own bound, escaped as a JSON string, plus the digest
/// and key. `parse` then holds the document itself to `MAX_DOCUMENT_BYTES`.
const APPLY_BODY_BYTES: usize = 2 * crate::application::blueprint::parse::MAX_DOCUMENT_BYTES + 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyBlueprintPayload {
    document: String,
    #[serde(default)]
    encoding: Option<String>,
    plan_digest: String,
    key: String,
}

/// 03D: apply a previewed document. `404` to a non-manager; `409` with the fresh digest for a
/// stale plan, or for a key used with another document; the step owner's refusal otherwise.
async fn apply_blueprint(
    State(blueprints): State<Arc<BlueprintUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<ApplyBlueprintPayload>,
) -> AppResult<axum::response::Response> {
    let encoding = match payload.encoding.as_deref() {
        None | Some("json") => Encoding::Json,
        Some("yaml") => Encoding::Yaml,
        Some(_) => {
            return Err(AppError::BadRequest(
                "blueprint.invalid: encoding is json or yaml".into(),
            ));
        }
    };
    let outcome = blueprints
        .apply(
            user.id,
            company_id,
            DepartmentId::new(department_id),
            payload.document.as_bytes(),
            encoding,
            payload.plan_digest,
            payload.key,
        )
        .await?;
    match outcome {
        Ok(application) => Ok(Json(serde_json::json!({
            "application": application.id,
            "operations": application.operations,
            "replayed": application.replayed,
        }))
        .into_response()),
        Err(refusal) => apply_refusal(refusal),
    }
}

/// An apply that changed nothing, as its status and body (03D.2).
fn apply_refusal(
    refusal: crate::application::ports::blueprint::ApplyRefusal,
) -> AppResult<axum::response::Response> {
    use crate::application::ports::blueprint::ApplyRefusal;
    use axum::http::StatusCode;
    let (status, body) = match refusal {
        ApplyRefusal::Stale { plan_digest } => (
            StatusCode::CONFLICT,
            serde_json::json!({"code": "blueprint.stale", "plan_digest": plan_digest}),
        ),
        ApplyRefusal::KeyConflict => (
            StatusCode::CONFLICT,
            serde_json::json!({"code": "blueprint.key_conflict"}),
        ),
        ApplyRefusal::Refused(refusals) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            serde_json::json!({
                "code": "blueprint.refused",
                "refusals": refusals.list,
                "truncated": refusals.truncated,
            }),
        ),
        ApplyRefusal::Deadline => (
            StatusCode::UNPROCESSABLE_ENTITY,
            serde_json::json!({
                "code": "blueprint.too_large",
                "message": "the apply ran past its time bound; apply part of the document first",
            }),
        ),
        ApplyRefusal::Operation { index, op, error } => {
            let (status, message) = match error {
                AppError::BadRequest(message) => (StatusCode::BAD_REQUEST, message),
                AppError::Conflict(message) => (StatusCode::CONFLICT, message),
                AppError::Forbidden(message) => (StatusCode::FORBIDDEN, message),
                AppError::NotFound(message) => (StatusCode::NOT_FOUND, message),
                other => return Err(other),
            };
            (
                status,
                serde_json::json!({
                    "code": "blueprint.operation_refused",
                    "message": message,
                    "operation": {"index": index, "op": op},
                }),
            )
        }
    };
    Ok((status, Json(body)).into_response())
}

async fn update_department_json(
    State(departments): State<Arc<DepartmentUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
    Json(payload): Json<DepartmentUpdatePayload>,
) -> AppResult<impl IntoResponse> {
    let edit = DepartmentEdit {
        kind: payload.kind,
        target_date: payload.target_date,
        escalation: payload.escalation,
        name: payload.name,
        slug: payload.slug,
        description: payload.description,
        charter: payload.charter,
        parent_id: payload
            .parent_id
            .map(|parent| parent.map(DepartmentId::new)),
        icon: payload.icon,
    };
    let department = departments
        .update_department(user.id, company_id, DepartmentId::new(department_id), edit)
        .await?;
    Ok((
        StatusCode::OK,
        Json(DepartmentResponse {
            success: true,
            department,
        }),
    ))
}

async fn delete_department_json(
    State(departments): State<Arc<DepartmentUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
) -> AppResult<impl IntoResponse> {
    departments
        .delete_department(user.id, company_id, DepartmentId::new(department_id))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `cancel_open_runs` asks to cancel the subtree's unfinished runs and archive in one write;
/// without it, open work refuses with `unit.archive_open_work` and its count.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchivePayload {
    #[serde(default)]
    cancel_open_runs: bool,
}

async fn archive_department_json(
    State(departments): State<Arc<DepartmentUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
    payload: Option<Json<ArchivePayload>>,
) -> AppResult<impl IntoResponse> {
    use crate::application::ports::department::OpenWork;
    let open = if payload.unwrap_or_default().cancel_open_runs {
        OpenWork::Cancel
    } else {
        OpenWork::Refuse
    };
    let department = departments
        .archive_department(user.id, company_id, DepartmentId::new(department_id), open)
        .await?;
    Ok((
        StatusCode::OK,
        Json(DepartmentResponse {
            success: true,
            department,
        }),
    ))
}

async fn restore_department_json(
    State(departments): State<Arc<DepartmentUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, department_id)): Path<(Uuid, Uuid)>,
) -> AppResult<impl IntoResponse> {
    let department = departments
        .restore_department(user.id, company_id, DepartmentId::new(department_id))
        .await?;
    Ok((
        StatusCode::OK,
        Json(DepartmentResponse {
            success: true,
            department,
        }),
    ))
}

async fn add_member_json(
    State(departments): State<Arc<DepartmentUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, department_id, principal_id)): Path<(Uuid, Uuid, Uuid)>,
) -> AppResult<impl IntoResponse> {
    departments
        .add_member(
            user.id,
            company_id,
            DepartmentId::new(department_id),
            PrincipalId::new(principal_id),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_member_json(
    State(departments): State<Arc<DepartmentUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, department_id, principal_id)): Path<(Uuid, Uuid, Uuid)>,
) -> AppResult<impl IntoResponse> {
    departments
        .remove_member(
            user.id,
            company_id,
            DepartmentId::new(department_id),
            PrincipalId::new(principal_id),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct RoleAssignmentPayload {
    decider: bool,
}

#[derive(Default, Deserialize)]
struct RoleRemovalQuery {
    successor: Option<Uuid>,
}

async fn assign_role_json(
    State(departments): State<Arc<DepartmentUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, department_id, role, principal_id)): Path<(Uuid, Uuid, String, Uuid)>,
    Json(payload): Json<RoleAssignmentPayload>,
) -> AppResult<impl IntoResponse> {
    let role = role_from_path(&role)?;
    departments
        .assign_role(
            user.id,
            company_id,
            DepartmentId::new(department_id),
            crate::application::ports::department::DepartmentRoleAssignment {
                role,
                principal: PrincipalId::new(principal_id),
                decider: payload.decider,
            },
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn clear_role_json(
    State(departments): State<Arc<DepartmentUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, department_id, role, principal_id)): Path<(Uuid, Uuid, String, Uuid)>,
    axum::extract::Query(query): axum::extract::Query<RoleRemovalQuery>,
) -> AppResult<impl IntoResponse> {
    let role = role_from_path(&role)?;
    departments
        .clear_role(
            user.id,
            company_id,
            DepartmentId::new(department_id),
            crate::application::ports::department::DepartmentRoleRemoval {
                role,
                principal: PrincipalId::new(principal_id),
                successor: query.successor.map(PrincipalId::new),
            },
        )
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The archive and restore routes alone, over just the use case, for tests that drive them with a
/// verified session and a database fixture of their own.
#[cfg(test)]
pub(crate) fn lifecycle_router() -> Router<Arc<DepartmentUseCases>> {
    Router::new()
        .route(
            "/api/companies/{company_id}/departments/{department_id}/archive",
            post(archive_department_json),
        )
        .route(
            "/api/companies/{company_id}/departments/{department_id}/restore",
            post(restore_department_json),
        )
}

#[cfg(test)]
#[path = "department_tests.rs"]
mod tests;
