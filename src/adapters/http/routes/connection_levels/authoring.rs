//! Manual, company-authorized HTTP setup; no credentials or discovery are accepted here.
use super::*;
use crate::application::{
    agent::ActionEffect,
    workflow::http::{HttpConnectionWrite, HttpOperation, HttpOrigin},
};
use crate::domain::workflow::TypeName;
use crate::entities::value_objects::HttpConnectionSlug;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Create {
    slug: HttpConnectionSlug,
    origin: HttpOrigin,
    /// The owning unit (Plan07); absent, the creator's default unit.
    #[serde(default)]
    unit_id: Option<Uuid>,
}
pub(super) async fn create(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(company): Path<Uuid>,
    Json(draft): Json<Create>,
) -> AppResult<Json<HttpConnection>> {
    Ok(Json(
        s.workflow
            .http_connections()
            .create_http(
                CompanyId::new(company),
                WorkflowActor::authenticated(user.id)?,
                draft
                    .unit_id
                    .map(crate::entities::department::DepartmentId::new),
                HttpConnectionWrite {
                    slug: draft.slug,
                    origin: draft.origin,
                    bearer: false,
                },
            )
            .await?,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RenameSlug {
    expected_revision: i64,
    slug: HttpConnectionSlug,
}
pub(super) async fn rename_slug(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(ConnectionPath { company, id }): Path<ConnectionPath>,
    Json(draft): Json<RenameSlug>,
) -> AppResult<Json<HttpConnection>> {
    Ok(Json(
        s.workflow
            .http_connections()
            .rename_http_slug(
                CompanyId::new(company),
                WorkflowActor::authenticated(user.id)?,
                id,
                draft.expected_revision,
                draft.slug,
            )
            .await?,
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Register {
    expected_revision: i64,
    name: String,
    input_schema: Value,
    output_schema: Value,
    effect: ActionEffect,
    approval_required: bool,
}
pub(super) async fn register(
    State(s): State<ConnectionServices>,
    user: AuthenticatedUser,
    Path(ConnectionPath { company, id }): Path<ConnectionPath>,
    Json(draft): Json<Register>,
) -> AppResult<Json<HttpConnection>> {
    let company = CompanyId::new(company);
    // `output_schema` is the response body's schema; the operation stores the result envelope
    // around it (finding 02 #2).
    let operation = HttpOperation::new(
        company,
        TypeName::parse(&draft.name)
            .map_err(|_| AppError::BadRequest("Invalid operation name".into()))?,
        draft.input_schema,
        draft.output_schema,
        draft.effect,
        1,
        draft.approval_required,
    )?;
    Ok(Json(
        s.workflow
            .http_connections()
            .register_http_operation(
                company,
                WorkflowActor::authenticated(user.id)?,
                id,
                draft.expected_revision,
                operation,
            )
            .await?,
    ))
}
