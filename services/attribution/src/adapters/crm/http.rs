//! Customer-record routes. Both authority classes authenticate before any body is
//! read; parsing and responses only — invariants live in the application module.
use super::{activities, enrollments, erasure, outreach, postgres, reports, segments};
use crate::{
    adapters::{
        identity::http::{csrf, session_token},
        management::Authorized,
        setup::{
            admission::Permit,
            http::{SetupHttp, header, uuid},
        },
    },
    application::{
        crm::{Error, Result, Status, invalid, profiles::*},
        identity::{CompanyId, Failure, Permission, verify_csrf},
        setup::KeyScope,
    },
};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use serde::de::DeserializeOwned;
use serde_json::json;
use std::sync::Arc;
use tokio::sync::Semaphore;

/// The public unsubscribe page reads a form body of at most this size.
const MAX_RECIPIENT_BODY: usize = 1024;
/// Concurrent public unsubscribe requests, bounded like the redirect.
const RECIPIENT_SLOTS: usize = 16;

#[derive(Clone)]
struct RecipientHttp {
    setup: SetupHttp,
    public: Arc<Semaphore>,
}

/// Profile writes carry at most 16 KiB of attributes plus identifiers and framing.
pub(crate) const MAX_CRM_BODY: usize = 32768;

pub fn router(setup: SetupHttp) -> Router<crate::adapters::http::HttpState> {
    Router::new()
        .route("/v1/profiles", get(list_profiles))
        .route("/v1/profiles/resolve", post(resolve))
        .route(
            "/v1/profiles/{id}",
            get(read_profile)
                .patch(update_profile)
                .delete(erase_profile),
        )
        .route("/v1/profiles/{id}/export", get(export_profile))
        .route("/v1/profiles/{id}/tags/{tag}", put(tag_on).delete(tag_off))
        .route("/v1/tags", get(list_tags))
        .route("/v1/suppressions", get(list_suppressions).post(suppress))
        .route("/v1/suppressions/{id}", delete(unsuppress))
        .route("/v1/contactability", post(contactability))
        .route("/v1/activity-types", get(list_types).post(create_type))
        .route("/v1/activity-types/{id}", get(read_type).patch(update_type))
        .route("/v1/activities", get(list_activities).post(record_activity))
        .route("/v1/profiles/{id}/activities", get(timeline))
        .route(
            "/v1/campaigns/{id}/stages",
            get(read_stages).put(put_stages),
        )
        .route("/v1/enrollments", get(list_enrollments).post(enroll))
        .route(
            "/v1/enrollments/{id}",
            get(read_enrollment).patch(update_enrollment),
        )
        .route("/v1/enrollments/{id}/history", get(enrollment_history))
        .route("/v1/unsubscribe-links", post(unsubscribe_link))
        .route(
            "/v1/stores/{id}/prospect-links",
            get(read_prospect_setting).put(put_prospect_setting),
        )
        .route("/v1/prospect-links", post(prospect_link))
        .route("/v1/segments", get(list_segments).post(create_segment))
        .route("/v1/segments/{id}", get(read_segment).patch(update_segment))
        .route("/v1/segments/{id}/profiles", get(segment_profiles))
        .route("/v1/segments/{id}/count", get(segment_count))
        .route("/v1/activity-analytics", get(activity_analytics))
        .route("/v1/activity-analytics/export", get(activity_analytics))
        .route("/v1/campaigns/{id}/flow", get(campaign_flow))
        .merge(super::pages::router())
        .with_state(setup.clone())
        .merge(
            Router::new()
                .route("/u/{token}", get(recipient).post(recipient))
                .with_state(RecipientHttp {
                    setup,
                    public: Arc::new(Semaphore::new(RECIPIENT_SLOTS)),
                }),
        )
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        match self {
            Error::Failure(failure) => failure.into_response(),
            Error::Rejected { status, code } => {
                let (status, message) = match status {
                    Status::Invalid => (StatusCode::BAD_REQUEST, "Invalid request"),
                    Status::Conflict => (StatusCode::CONFLICT, "Conflicting state"),
                    Status::NotFound => (StatusCode::NOT_FOUND, "Resource not found"),
                    Status::Forbidden => (StatusCode::FORBIDDEN, "Access denied"),
                    Status::Unavailable => (
                        StatusCode::SERVICE_UNAVAILABLE,
                        "Report did not finish in time",
                    ),
                };
                crate::adapters::http::problem(status, code, message, uuid::Uuid::new_v4())
            }
            Error::IdentifierConflict(profiles) => (
                StatusCode::CONFLICT,
                Json(json!({
                    "code": "identifier_conflict",
                    "message": "The identifiers belong to different profiles",
                    "correlation_id": uuid::Uuid::new_v4(),
                    "profile_ids": profiles,
                })),
            )
                .into_response(),
        }
    }
}

/// Authenticates a store key holding `scope`, or a signed-in user holding
/// `permission` with CSRF on every non-GET. `scope: None` routes refuse keys.
pub(crate) async fn access(
    state: &SetupHttp,
    headers: &HeaderMap,
    method: &Method,
    permission: Permission,
    scope: Option<KeyScope>,
) -> Result<(Authorized, Option<Permit>)> {
    access_any(state, headers, method, permission, scope.as_slice()).await
}

/// As [`access`], accepting a key that holds any of `scopes`; an empty list refuses keys.
pub(crate) async fn access_any(
    state: &SetupHttp,
    headers: &HeaderMap,
    method: &Method,
    permission: Permission,
    scopes: &[KeyScope],
) -> Result<(Authorized, Option<Permit>)> {
    if headers.contains_key("authorization") {
        if scopes.is_empty() {
            return Err(Error::Failure(Failure::Forbidden));
        }
        let key = state
            .store
            .merchant_any(&state.identity.service, &state.admission, headers, scopes)
            .await?;
        return Ok((Authorized::Key(key), None));
    }
    let token = session_token(headers)?;
    let company = CompanyId(uuid(header(headers, "x-company-id")?)?);
    let principal = state
        .identity
        .service
        .company(&token, company, permission)
        .await?;
    let permit = state.admission.enter(company)?;
    if method != Method::GET && method != Method::HEAD {
        verify_csrf(
            &principal.principal.session.csrf,
            csrf(&state.identity.config, headers)?,
        )?;
    }
    Ok((Authorized::User(principal), Some(permit)))
}

pub(crate) async fn body<T: DeserializeOwned>(request: Request, limit: usize) -> Result<T> {
    if request.uri().query().is_some() {
        return Err(invalid("query_invalid"));
    }
    let bytes = to_bytes(request.into_body(), limit)
        .await
        .map_err(|_| Failure::TooLarge)?;
    serde_json::from_slice(&bytes).map_err(|_| invalid("body_invalid"))
}

pub(crate) fn query<T: DeserializeOwned>(request: &Request) -> Result<T> {
    Ok(Query::<T>::try_from_uri(request.uri())
        .map_err(|_| invalid("query_invalid"))?
        .0)
}

fn no_query(request: &Request) -> Result<()> {
    if request.uri().query().is_some() {
        Err(invalid("query_invalid"))
    } else {
        Ok(())
    }
}

/// The path is `/v1/<collection>/<id>[/...]`; segments are validated, never trusted.
pub(crate) fn segment(request: &Request, index: usize) -> Result<String> {
    let path = request.uri().path();
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let raw = parts.get(index).ok_or(Error::Failure(Failure::NotFound))?;
    percent(raw)
}

fn percent(raw: &str) -> Result<String> {
    let mut bytes = Vec::with_capacity(raw.len());
    let mut iter = raw.bytes();
    while let Some(b) = iter.next() {
        if b == b'%' {
            let hi = iter.next().ok_or(invalid("path_invalid"))?;
            let lo = iter.next().ok_or(invalid("path_invalid"))?;
            let hex = |c: u8| (c as char).to_digit(16).ok_or(invalid("path_invalid"));
            bytes.push((hex(hi)? * 16 + hex(lo)?) as u8);
        } else {
            bytes.push(b);
        }
    }
    String::from_utf8(bytes).map_err(|_| invalid("path_invalid"))
}

pub(crate) fn path_id(request: &Request, index: usize) -> Result<uuid::Uuid> {
    Ok(uuid(&segment(request, index)?)?)
}

async fn resolve(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        Some(KeyScope::ProfilesWrite),
    )
    .await?;
    let write: ResolveRequest = body(request, MAX_CRM_BODY).await?;
    let (created, value) = postgres::resolve(&state.store, &p, write).await?;
    Ok((
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(value),
    )
        .into_response())
}

async fn list_profiles(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::ProfilesRead),
    )
    .await?;
    let q: ProfileQuery = query(&request)?;
    Ok(Json(postgres::list(&state.store, &p, q).await?).into_response())
}

async fn read_profile(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    no_query(&request)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::ProfilesRead),
    )
    .await?;
    Ok(Json(postgres::read(&state.store, &p, id).await?).into_response())
}

async fn update_profile(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        Some(KeyScope::ProfilesWrite),
    )
    .await?;
    let update: ProfileUpdate = body(request, MAX_CRM_BODY).await?;
    Ok(Json(postgres::update(&state.store, &p, id, update).await?).into_response())
}

async fn tag_change(state: SetupHttp, request: Request, present: bool) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let tag = segment(&request, 4)?;
    no_query(&request)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        Some(KeyScope::ProfilesWrite),
    )
    .await?;
    let bytes = to_bytes(request.into_body(), 0)
        .await
        .map_err(|_| Failure::TooLarge)?;
    if !bytes.is_empty() {
        return Err(invalid("body_invalid"));
    }
    postgres::set_tag(&state.store, &p, id, &tag, present).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
async fn tag_on(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    tag_change(state, request, true).await
}
async fn tag_off(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    tag_change(state, request, false).await
}

async fn list_tags(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::ProfilesRead),
    )
    .await?;
    let q: StoreQuery = query(&request)?;
    Ok(Json(postgres::tags(&state.store, &p, q).await?).into_response())
}

async fn suppress(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        Some(KeyScope::ProfilesWrite),
    )
    .await?;
    let write: SuppressionWrite = body(request, 4096).await?;
    let (created, value) = postgres::suppress(&state.store, &p, write).await?;
    Ok((
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(value),
    )
        .into_response())
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EraseQuery {
    #[serde(default)]
    suppress_identifiers: Option<String>,
}

/// `DELETE /v1/profiles/{id}` (plan 06, G3): 202 with the erasing state.
async fn erase_profile(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let q: EraseQuery = query(&request)?;
    let suppress = match q.suppress_identifiers.as_deref() {
        None | Some("false") => false,
        Some("true") => true,
        Some(_) => return Err(invalid("query_invalid")),
    };
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageIntegrations,
        None,
    )
    .await?;
    let bytes = to_bytes(request.into_body(), 0)
        .await
        .map_err(|_| Failure::TooLarge)?;
    if !bytes.is_empty() {
        return Err(invalid("body_invalid"));
    }
    let value = erasure::erase(&state.store, &p, id, suppress).await?;
    Ok((StatusCode::ACCEPTED, Json(value)).into_response())
}

/// `GET /v1/profiles/{id}/export` (plan 06, G9): read and committed before the
/// document is sent, as an attachment that is never cached.
async fn export_profile(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    no_query(&request)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageIntegrations,
        None,
    )
    .await?;
    let document = erasure::export(&state.store, &p, id).await?;
    let body = serde_json::to_vec(&document).map_err(|_| Failure::Unavailable)?;
    Ok((
        [
            (
                axum::http::header::CONTENT_TYPE,
                "application/json".to_owned(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename=profile-{id}.json"),
            ),
            (axum::http::header::CACHE_CONTROL, "no-store".to_owned()),
        ],
        body,
    )
        .into_response())
}

async fn unsuppress(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    no_query(&request)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageIntegrations,
        None,
    )
    .await?;
    let bytes = to_bytes(request.into_body(), 0)
        .await
        .map_err(|_| Failure::TooLarge)?;
    if !bytes.is_empty() {
        return Err(invalid("body_invalid"));
    }
    postgres::unsuppress(&state.store, &p, id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn list_suppressions(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageIntegrations,
        None,
    )
    .await?;
    let q: StoreQuery = query(&request)?;
    Ok(Json(postgres::suppressions(&state.store, &p, q).await?).into_response())
}

async fn contactability(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::ProfilesRead),
    )
    .await?;
    let check: ContactabilityRequest = body(request, MAX_CRM_BODY).await?;
    Ok(Json(postgres::contactability(&state.store, &p, check).await?).into_response())
}

fn created(created: bool, value: serde_json::Value) -> Response {
    (
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        Json(value),
    )
        .into_response()
}

async fn create_type(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        Some(KeyScope::DefinitionsWrite),
    )
    .await?;
    let write = body(request, MAX_CRM_BODY).await?;
    let (was_created, value) = activities::create_type(&state.store, &p, write).await?;
    Ok(created(was_created, value))
}

async fn list_types(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::DefinitionsWrite),
    )
    .await?;
    let q = query(&request)?;
    Ok(Json(activities::list_types(&state.store, &p, q).await?).into_response())
}

async fn read_type(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    no_query(&request)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::DefinitionsWrite),
    )
    .await?;
    Ok(Json(activities::read_type(&state.store, &p, id).await?).into_response())
}

async fn update_type(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        Some(KeyScope::DefinitionsWrite),
    )
    .await?;
    let update = body(request, MAX_CRM_BODY).await?;
    Ok(Json(activities::update_type(&state.store, &p, id, update).await?).into_response())
}

async fn record_activity(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        Some(KeyScope::ActivitiesWrite),
    )
    .await?;
    let write = body(request, MAX_CRM_BODY).await?;
    let (was_created, value) = activities::record(&state.store, &p, write).await?;
    Ok(created(was_created, value))
}

async fn list_activities(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::ProfilesRead),
    )
    .await?;
    let q = query(&request)?;
    Ok(Json(activities::list_activities(&state.store, &p, q).await?).into_response())
}

async fn timeline(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::ProfilesRead),
    )
    .await?;
    let q = query(&request)?;
    Ok(Json(activities::timeline(&state.store, &p, id, q).await?).into_response())
}

async fn read_stages(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::DefinitionsWrite),
    )
    .await?;
    no_query(&request)?;
    Ok(Json(enrollments::read_stages(&state.store, &p, id).await?).into_response())
}

async fn put_stages(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        Some(KeyScope::DefinitionsWrite),
    )
    .await?;
    let write = body(request, MAX_CRM_BODY).await?;
    Ok(Json(enrollments::put_stages(&state.store, &p, id, write).await?).into_response())
}

async fn enroll(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        Some(KeyScope::ProfilesWrite),
    )
    .await?;
    let write = body(request, MAX_CRM_BODY).await?;
    let (was_created, value) = enrollments::enroll(&state.store, &p, write).await?;
    Ok(created(was_created, value))
}

async fn list_enrollments(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::ProfilesRead),
    )
    .await?;
    let q = query(&request)?;
    Ok(Json(enrollments::list(&state.store, &p, q).await?).into_response())
}

async fn read_enrollment(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::ProfilesRead),
    )
    .await?;
    no_query(&request)?;
    Ok(Json(enrollments::read(&state.store, &p, id).await?).into_response())
}

async fn update_enrollment(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        Some(KeyScope::ProfilesWrite),
    )
    .await?;
    let write = body(request, MAX_CRM_BODY).await?;
    Ok(Json(enrollments::update(&state.store, &p, id, write).await?).into_response())
}

async fn enrollment_history(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::ProfilesRead),
    )
    .await?;
    let q = query(&request)?;
    Ok(Json(enrollments::history_list(&state.store, &p, id, q).await?).into_response())
}

async fn unsubscribe_link(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access_any(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        &outreach::UNSUBSCRIBE_SCOPES,
    )
    .await?;
    let write = body(request, MAX_CRM_BODY).await?;
    let (was_created, value) = outreach::create_unsubscribe_link(
        &state.store,
        &p,
        write,
        &state.identity.config.public_origin,
    )
    .await?;
    Ok(created(was_created, value))
}

async fn read_prospect_setting(
    State(state): State<SetupHttp>,
    request: Request,
) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        None,
    )
    .await?;
    Ok(Json(outreach::read_setting(&state.store, &p, id).await?).into_response())
}

async fn put_prospect_setting(
    State(state): State<SetupHttp>,
    request: Request,
) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageIntegrations,
        None,
    )
    .await?;
    let write = body(request, MAX_CRM_BODY).await?;
    Ok(Json(outreach::put_setting(&state.store, &p, id, write).await?).into_response())
}

async fn prospect_link(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        Some(KeyScope::LinksWrite),
    )
    .await?;
    let write = body(request, MAX_CRM_BODY).await?;
    let (was_created, value) = outreach::create_prospect_link(&state.store, &p, write).await?;
    Ok(created(was_created, value))
}

async fn create_segment(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        Some(KeyScope::DefinitionsWrite),
    )
    .await?;
    let write = body(request, MAX_CRM_BODY).await?;
    let (was_created, value) = segments::create(&state.store, &p, write).await?;
    Ok(created(was_created, value))
}

async fn update_segment(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::ManageLinks,
        Some(KeyScope::DefinitionsWrite),
    )
    .await?;
    let update = body(request, MAX_CRM_BODY).await?;
    Ok(Json(segments::update(&state.store, &p, id, update).await?).into_response())
}

async fn read_segment(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    no_query(&request)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::ProfilesRead),
    )
    .await?;
    Ok(Json(segments::read(&state.store, &p, id).await?).into_response())
}

async fn list_segments(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::ProfilesRead),
    )
    .await?;
    let q = query(&request)?;
    Ok(Json(segments::list(&state.store, &p, q).await?).into_response())
}

async fn segment_profiles(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::ProfilesRead),
    )
    .await?;
    let q = query(&request)?;
    Ok(Json(segments::profiles(&state.store, &p, id, q).await?).into_response())
}

async fn segment_count(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    no_query(&request)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::ProfilesRead),
    )
    .await?;
    Ok(Json(segments::count(&state.store, &p, id).await?).into_response())
}

/// `GET /v1/activity-analytics` and `/export` (05B.1–7).
async fn activity_analytics(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::AnalyticsRead),
    )
    .await?;
    let export = request.uri().path().ends_with("/export");
    let q: crate::application::crm::reports::AnalyticsQuery = query(&request)?;
    let report = reports::activity_analytics(&state.store, &p, q.validate(export)?, export).await?;
    if export {
        Ok((
            [
                (axum::http::header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                (
                    axum::http::header::CONTENT_DISPOSITION,
                    "attachment; filename=activity-analytics.csv",
                ),
            ],
            reports::csv(&report),
        )
            .into_response())
    } else {
        Ok(Json(report).into_response())
    }
}

/// `GET /v1/campaigns/{id}/flow` (05B.8).
async fn campaign_flow(State(state): State<SetupHttp>, request: Request) -> Result<Response> {
    let id = path_id(&request, 2)?;
    let (p, _permit) = access(
        &state,
        request.headers(),
        request.method(),
        Permission::Read,
        Some(KeyScope::AnalyticsRead),
    )
    .await?;
    let q: crate::application::crm::reports::FlowQuery = query(&request)?;
    Ok(Json(reports::flow(&state.store, &p, id, q.validate()?).await?).into_response())
}

/// `GET` and `POST /u/{token}`. Every outcome is a recipient page; only a committed
/// entry is confirmed. `GET` never writes: mail filters open links on delivery.
async fn recipient(
    State(state): State<RecipientHttp>,
    Path(token): Path<String>,
    request: Request,
) -> Response {
    use crate::adapters::html::recipient as page;
    if !crate::application::crm::outreach::token_shape(&token) {
        return page::not_valid();
    }
    let Ok(_public) = state.public.try_acquire() else {
        return page::busy();
    };
    let post = request.method() == Method::POST;
    if post
        && to_bytes(request.into_body(), MAX_RECIPIENT_BODY)
            .await
            .is_err()
    {
        return page::too_large();
    }
    let setup = &state.setup;
    let company = match outreach::unsubscribe_scope(&setup.store, &token).await {
        Ok(company) => company,
        Err(Error::Failure(Failure::NotFound)) => return page::not_valid(),
        Err(_) => return page::not_recorded(),
    };
    let Ok(_tenant) = setup.admission.enter(company) else {
        return page::busy();
    };
    if !post {
        return page::form(&token);
    }
    // One status for every lifecycle state, so the page reveals none of them.
    let Ok(ticket) = setup.identity.service.tenant(company).await else {
        return page::not_recorded();
    };
    match outreach::unsubscribe(&setup.store, company, &ticket, &token).await {
        outreach::Unsubscribed::Recorded => page::done(),
        outreach::Unsubscribed::NotRecorded(Error::Failure(Failure::NotFound)) => page::not_valid(),
        outreach::Unsubscribed::NotRecorded(_) => page::not_recorded(),
        outreach::Unsubscribed::Unconfirmed => page::unconfirmed(),
    }
}
