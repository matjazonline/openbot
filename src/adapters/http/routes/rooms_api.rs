//! The rooms JSON API (09R-P05-D2 D2.1): thin adapters over the use cases the `/ui/rooms` routes
//! call, so authority and refusals are the same. Anything the caller may not see is not found.
use std::sync::Arc;

use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, FromRef, FromRequestParts, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::adapters::http::auth::AuthenticatedUser;
use crate::app_error::{AppError, AppResult};
use crate::application::meetings::{
    MeetingRuntime,
    dispatch::{MeetingActor, MeetingTarget, join_command},
};
use crate::application::ports::channel::{ChannelWrite, RoomCreate, RoomRosterChange};
use crate::entities::channel::{Channel, MAX_ROOM_MEMBERS, RoomDiscussion, RoomMember};
use crate::entities::department::DepartmentId;
use crate::entities::room_addressing::MentionSpan;
use crate::entities::transport::PrincipalId;
use crate::entities::user::Viewer;
use crate::use_cases::channel::ChannelUseCases;
use crate::use_cases::thread::{RoomApiPost, RoomApiPosted, ThreadUseCases};

/// The whole request a room route reads (05B.1).
const MAX_ROOM_API_BODY_BYTES: usize = 256 * 1024;
const DEFAULT_DISCUSSIONS: usize = 20;
const MAX_DISCUSSIONS: usize = 50;

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<ChannelUseCases>: FromRef<S>,
    Arc<ThreadUseCases>: FromRef<S>,
    AuthenticatedUser: FromRequestParts<S>,
    Viewer: FromRequestParts<S>,
{
    Router::new()
        .route(
            "/api/companies/{company_id}/rooms",
            get(list_rooms).post(create_room),
        )
        .route(
            "/api/companies/{company_id}/rooms/{room_id}/members",
            get(list_members).post(add_member),
        )
        .route(
            "/api/companies/{company_id}/rooms/{room_id}/members/{principal_id}",
            delete(remove_member),
        )
        .route(
            "/api/companies/{company_id}/rooms/{room_id}/threads/{thread_id}/pause",
            post(pause_thread),
        )
        .route(
            "/api/companies/{company_id}/rooms/{room_id}/threads/{thread_id}/resume",
            post(resume_thread),
        )
        .route(
            "/api/companies/{company_id}/rooms/{room_id}/threads/{thread_id}/discussions",
            get(list_discussions),
        )
        .route(
            "/api/companies/{company_id}/rooms/{room_id}/messages",
            post(post_message),
        )
        .layer(DefaultBodyLimit::max(MAX_ROOM_API_BODY_BYTES))
}

fn room_not_found() -> AppError {
    AppError::NotFound("Room not found".into())
}

/// Not-found for anything the caller may not see, so a refusal never confirms an id.
fn hidden(error: AppError) -> AppError {
    match error {
        AppError::Forbidden(_) => room_not_found(),
        error => error,
    }
}

#[derive(Debug, Serialize)]
struct RoomListEntry {
    room: Channel,
    managed: bool,
    readable: bool,
    members: usize,
}

async fn list_rooms(
    State(channels): State<Arc<ChannelUseCases>>,
    viewer: Viewer,
    Path(company_id): Path<Uuid>,
) -> AppResult<Json<Vec<RoomListEntry>>> {
    let rows = channels
        .list_room_rows(&viewer, company_id)
        .await
        .map_err(hidden)?;
    Ok(Json(
        rows.into_iter()
            .map(|row| RoomListEntry {
                room: row.channel,
                managed: row.managed,
                readable: row.readable,
                members: row.members,
            })
            .collect(),
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateRoomBody {
    name: String,
    slug: Option<String>,
    description: Option<String>,
    department_id: Uuid,
    #[serde(default)]
    members: Vec<Uuid>,
}

async fn create_room(
    State(channels): State<Arc<ChannelUseCases>>,
    user: AuthenticatedUser,
    Path(company_id): Path<Uuid>,
    Json(body): Json<CreateRoomBody>,
) -> AppResult<Response> {
    if body.members.len() > MAX_ROOM_MEMBERS {
        return Err(AppError::BadRequest(format!(
            "A room has at most {MAX_ROOM_MEMBERS} members."
        )));
    }
    let slug = body
        .slug
        .as_deref()
        .map(str::trim)
        .filter(|slug| !slug.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| crate::use_cases::channel::slugify(&body.name));
    let room = RoomCreate {
        settings: ChannelWrite {
            name: body.name.trim().to_owned(),
            description: body
                .description
                .map(|description| description.trim().to_owned())
                .filter(|description| !description.is_empty()),
            slug,
            alias_slugs: Vec::new(),
            participant_emails: None,
            enabled: true,
            add_3rd_party: false,
            created_by: None,
            department_id: Some(DepartmentId::new(body.department_id)),
        },
        members: body.members.into_iter().map(PrincipalId::new).collect(),
    };
    let room = channels
        .create_room(user.id, company_id, room)
        .await
        .map_err(hidden)?;
    Ok((StatusCode::CREATED, Json(room)).into_response())
}

async fn list_members(
    State(channels): State<Arc<ChannelUseCases>>,
    viewer: Viewer,
    Path((company_id, room_id)): Path<(Uuid, Uuid)>,
) -> AppResult<Json<Vec<RoomMember>>> {
    Ok(Json(
        channels
            .room_members(&viewer, company_id, room_id)
            .await
            .map_err(hidden)?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MemberBody {
    principal_id: Uuid,
}

async fn add_member(
    State(channels): State<Arc<ChannelUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, room_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<MemberBody>,
) -> AppResult<StatusCode> {
    channels
        .change_room_roster(
            user.id,
            company_id,
            room_id,
            RoomRosterChange::Add(PrincipalId::new(body.principal_id)),
        )
        .await
        .map_err(hidden)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_member(
    State(channels): State<Arc<ChannelUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, room_id, principal_id)): Path<(Uuid, Uuid, Uuid)>,
) -> AppResult<StatusCode> {
    channels
        .change_room_roster(
            user.id,
            company_id,
            room_id,
            RoomRosterChange::Remove(PrincipalId::new(principal_id)),
        )
        .await
        .map_err(hidden)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn pause_thread(
    State(channels): State<Arc<ChannelUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, room_id, thread_id)): Path<(Uuid, Uuid, Uuid)>,
) -> AppResult<StatusCode> {
    channels
        .pause_room_thread(user.id, company_id, room_id, thread_id)
        .await
        .map_err(hidden)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn resume_thread(
    State(channels): State<Arc<ChannelUseCases>>,
    user: AuthenticatedUser,
    Path((company_id, room_id, thread_id)): Path<(Uuid, Uuid, Uuid)>,
) -> AppResult<StatusCode> {
    channels
        .resume_room_thread(user.id, company_id, room_id, thread_id)
        .await
        .map_err(hidden)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
struct DiscussionsQuery {
    limit: Option<usize>,
}

async fn list_discussions(
    State(channels): State<Arc<ChannelUseCases>>,
    viewer: Viewer,
    Path((company_id, room_id, thread_id)): Path<(Uuid, Uuid, Uuid)>,
    Query(query): Query<DiscussionsQuery>,
) -> AppResult<Json<Vec<RoomDiscussion>>> {
    let limit = query.limit.unwrap_or(DEFAULT_DISCUSSIONS);
    if !(1..=MAX_DISCUSSIONS).contains(&limit) {
        return Err(AppError::BadRequest("limit must be 1 to 50.".into()));
    }
    Ok(Json(
        channels
            .room_discussions(&viewer, company_id, room_id, thread_id, limit)
            .await
            .map_err(hidden)?,
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MessageBody {
    thread_id: Option<Uuid>,
    subject: Option<String>,
    text_body: String,
    #[serde(default)]
    mentions: Vec<MentionSpan>,
    reply_to_message_id: Option<Uuid>,
}

#[derive(Debug, Serialize)]
struct PostedMessage {
    message_id: Uuid,
    thread_id: Uuid,
}

/// The addressed-message operation: the composer's ingest, kept in-app, with a required
/// `Idempotency-Key`. First acceptance answers 201; a repeat of it answers 200 with the same ids.
async fn post_message(
    State(channels): State<Arc<ChannelUseCases>>,
    State(threads): State<Arc<ThreadUseCases>>,
    meetings: Option<Extension<Arc<MeetingRuntime>>>,
    viewer: Viewer,
    Path((company_id, room_id)): Path<(Uuid, Uuid)>,
    headers: HeaderMap,
    Json(body): Json<MessageBody>,
) -> AppResult<Response> {
    let key = headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| AppError::BadRequest("Idempotency-Key is required.".into()));
    if let Some(join) = join_command(&body.text_body) {
        let result = async {
            let key = key?;
            let room = channels
                .get_readable_channel(&viewer, company_id, room_id)
                .await
                .map_err(hidden)?
                .filter(Channel::is_room)
                .ok_or_else(room_not_found)?;
            if key.is_empty()
                || key.len() > crate::use_cases::thread::MAX_ROOM_API_KEY_BYTES
                || !key.bytes().all(|byte| byte.is_ascii_graphic())
            {
                return Err(AppError::BadRequest(
                    "Idempotency-Key must be 1 to 128 visible ASCII characters.".into(),
                ));
            }
            let actor = MeetingActor {
                company: crate::domain::workflow::CompanyId::new(company_id),
                user: viewer.user_id,
            };
            let target = MeetingTarget {
                channel_id: Some(room.id),
                thread_id: body.thread_id,
                access_level: crate::entities::access_level::AccessLevel::PUBLIC,
            };
            super::meetings::propose_command(
                meetings.as_ref().map(|Extension(value)| value.as_ref()),
                actor,
                target,
                crate::use_cases::thread::room_api_nonce(company_id, room_id, viewer.user_id, &key),
                join,
            )
            .await
        }
        .await;
        return Ok(match result {
            Ok(confirmation) => {
                super::meetings::private((StatusCode::ACCEPTED, Json(confirmation)))
            }
            Err(error) => super::meetings::private(error),
        });
    }
    let key = key?.to_owned();
    let post = RoomApiPost {
        thread_id: body.thread_id,
        subject: body.subject,
        text_body: body.text_body,
        mentions: body.mentions,
        reply_to_message_id: body.reply_to_message_id,
        key,
    };
    let (status, message_id, thread_id) = match threads
        .post_room_message(&viewer, company_id, room_id, post)
        .await
        .map_err(hidden)?
    {
        RoomApiPosted::Created {
            message_id,
            thread_id,
        } => (StatusCode::CREATED, message_id, thread_id),
        RoomApiPosted::Replayed {
            message_id,
            thread_id,
        } => (StatusCode::OK, message_id, thread_id),
    };
    Ok((
        status,
        Json(PostedMessage {
            message_id,
            thread_id,
        }),
    )
        .into_response())
}
