use std::{convert::Infallible, sync::Arc, time::Duration};

use axum::{
    Extension, Json, Router,
    extract::{FromRef, FromRequestParts, Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{
        Html, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, post},
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    adapters::http::{auth::AuthenticatedUser, pages, session::SessionAuthority},
    app_error::{AppError, AppResult},
    application::meetings::{
        MeetingServices,
        browse::{MeetingPagePosition, MeetingPanelScope},
        dispatch::MeetingTarget,
        transcript::ExportKind,
    },
};

use super::{actor, private, runtime, scoped};

pub(super) fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<MeetingServices>: FromRef<S>,
    AuthenticatedUser: FromRequestParts<S>,
{
    Router::new()
        .route("/ui/meetings", get(workspace))
        .route("/ui/meetings/panel", get(panel))
        .route("/ui/meetings/workspace", get(workspace_fragment))
        .route(
            "/api/companies/{company_id}/meetings/calendar-accounts",
            get(calendar_accounts),
        )
        .route(
            "/api/companies/{company_id}/meetings/calendar-accounts/{account}/browse",
            post(calendar_browse),
        )
        .route("/ui/meetings/events", get(events))
        .route("/ui/meetings/recorder", get(recorder))
        .route("/ui/meetings/{meeting_id}", get(detail))
        .route("/ui/meetings/{meeting_id}/download/{kind}", get(download))
        .route(
            "/api/companies/{company_id}/meetings/{meeting_id}",
            get(snapshot).delete(remove),
        )
        .route(
            "/api/companies/{company_id}/meetings/{meeting_id}/erasure/{operation}",
            get(erasure_status),
        )
        .route(
            "/api/companies/{company_id}/meetings/{meeting_id}/share",
            post(share),
        )
}

#[derive(Clone, Deserialize)]
struct Scope {
    company_id: Uuid,
    channel_id: Option<Uuid>,
    after_time: Option<chrono::DateTime<chrono::Utc>>,
    after_id: Option<Uuid>,
}

impl Scope {
    fn panel(&self, user: &AuthenticatedUser) -> MeetingPanelScope {
        MeetingPanelScope {
            actor: actor(user, self.company_id),
            channel: self.channel_id,
        }
    }

    fn after(&self) -> Option<MeetingPagePosition> {
        Some(MeetingPagePosition {
            updated_at: self.after_time?,
            id: self.after_id?,
        })
    }
}

fn unavailable() -> AppError {
    AppError::NotFound("Meeting is unavailable.".into())
}

async fn session_live(
    sessions: &SessionAuthority,
    headers: &HeaderMap,
    user: &AuthenticatedUser,
) -> AppResult<()> {
    if !sessions
        .user_from_headers(headers)
        .await?
        .is_some_and(|session| session.user_id == user.id)
    {
        return Err(unavailable());
    }
    Ok(())
}

async fn workspace(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Extension(sessions): Extension<Arc<SessionAuthority>>,
    headers: HeaderMap,
    Query(scope): Query<Scope>,
) -> AppResult<Response> {
    let list = runtime(&services)?
        .browser
        .store
        .panel(scope.panel(&user), scope.after())
        .await?;
    session_live(&sessions, &headers, &user).await?;
    let content =
        pages::meetings::workspace(scope.company_id, scope.channel_id, scope.after(), &list);
    Ok(private(Html(pages::base_layout("Meetings", &content))))
}

async fn workspace_fragment(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Extension(sessions): Extension<Arc<SessionAuthority>>,
    headers: HeaderMap,
    Query(scope): Query<Scope>,
) -> AppResult<Response> {
    let list = runtime(&services)?
        .browser
        .store
        .panel(scope.panel(&user), scope.after())
        .await?;
    session_live(&sessions, &headers, &user).await?;
    Ok(private(Html(pages::meetings::panel(
        scope.company_id,
        scope.channel_id,
        scope.after(),
        &list,
    ))))
}

async fn panel(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Extension(sessions): Extension<Arc<SessionAuthority>>,
    headers: HeaderMap,
    Query(scope): Query<Scope>,
) -> AppResult<Response> {
    let list = runtime(&services)?
        .browser
        .store
        .panel(scope.panel(&user), scope.after())
        .await?;
    session_live(&sessions, &headers, &user).await?;
    Ok(private(Html(pages::meetings::rows(
        scope.company_id,
        scope.channel_id,
        &list,
    ))))
}

async fn events(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Extension(sessions): Extension<Arc<SessionAuthority>>,
    events: Option<Extension<crate::infra::events::MailboxEvents>>,
    headers: HeaderMap,
    Query(scope): Query<Scope>,
) -> AppResult<Response> {
    let browser = runtime(&services)?.browser.clone();
    let scoped = scope.panel(&user);
    let mut changes = events.map(|Extension(events)| events.subscribe());
    let after = scope.after();
    let initial = browser.store.panel(scoped, after).await?;
    let stream = async_stream::stream! {
        let mut previous = None;
        let mut next = Some(initial);
        loop {
            let state = match next.take() {
                Some(initial) => Ok(initial),
                None => browser.store.panel(scoped, after).await,
            };
            let Ok(state) = state else {
                yield Ok::<_, Infallible>(Event::default().event("access").data(""));
                break;
            };
            if session_live(&sessions, &headers, &user).await.is_err() {
                yield Ok(Event::default().event("access").data(""));
                break;
            }
            let revision: Vec<_> = state.rows.iter().map(|row| (row.id,row.updated_at,row.thread_id)).collect();
            // The first wake-up reconciles the interval between visible render and subscription.
            if previous.as_ref() != Some(&revision) {
                yield Ok(Event::default().event("meetings").data(""));
            }
            previous = Some(revision);
            let delay = tokio::time::sleep(Duration::from_secs(4));
            if let Some(changes) = &mut changes {
                tokio::select! {
                    _=delay=>{},
                    _=async {
                        loop {
                            match changes.recv().await {
                                Ok(crate::infra::events::MailboxEvent::MeetingChanged(company))
                                   if company==scoped.actor.company.as_uuid() => break,
                                Ok(event) if event.is_resync()=>break,
                                Err(_)=>break,
                                _=>{},
                            }
                        }
                    }=>{},
                }
            } else {
                delay.await;
            }
        }
    };
    Ok(private(Sse::new(stream).keep_alive(KeepAlive::default())))
}

async fn calendar_accounts(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Extension(sessions): Extension<Arc<SessionAuthority>>,
    headers: HeaderMap,
    Path(company): Path<Uuid>,
) -> AppResult<Response> {
    let accounts = runtime(&services)?
        .calendar_browser
        .accounts(actor(&user, company))
        .await?;
    session_live(&sessions, &headers, &user).await?;
    Ok(private(Json(accounts)))
}

async fn calendar_browse(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Extension(sessions): Extension<Arc<SessionAuthority>>,
    headers: HeaderMap,
    Path((company, account)): Path<(Uuid, Uuid)>,
) -> AppResult<Response> {
    let events = runtime(&services)?
        .calendar_browser
        .browse_primary(actor(&user, company), account)
        .await?;
    session_live(&sessions, &headers, &user).await?;
    Ok(private(Json(events)))
}

async fn recorder(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Extension(sessions): Extension<Arc<SessionAuthority>>,
    headers: HeaderMap,
    Query(scope): Query<Scope>,
) -> AppResult<Response> {
    let view = runtime(&services)?
        .browser
        .store
        .panel(scope.panel(&user), None)
        .await?;
    session_live(&sessions, &headers, &user).await?;
    if !view.controls.record {
        return Err(unavailable());
    }
    let content = pages::meetings::recorder(
        scope.company_id,
        scope.channel_id,
        view.controls.inspect_file,
    );
    Ok(private(Html(pages::base_layout(
        "Record a meeting",
        &content,
    ))))
}

#[derive(Deserialize)]
struct DetailQuery {
    company_id: Uuid,
    #[serde(default)]
    search: String,
    #[serde(default)]
    page: usize,
}

async fn detail(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Extension(sessions): Extension<Arc<SessionAuthority>>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Query(query): Query<DetailQuery>,
) -> AppResult<Response> {
    let actor = actor(&user, query.company_id);
    let meeting = scoped(actor, id);
    let browser = &runtime(&services)?.browser;
    let initial = browser.store.meeting(actor, meeting).await?;
    let transcript = if initial.status == "completed" {
        Some(browser.read_transcript(actor, meeting).await?)
    } else {
        None
    };
    let row = browser.store.meeting(actor, meeting).await?;
    let destinations =
        if row.can_control && row.visibility == "private_requester" && row.status == "completed" {
            browser.store.destinations(actor, row.access_level).await?
        } else {
            Vec::new()
        };
    session_live(&sessions, &headers, &user).await?;
    let content = pages::meetings::detail(
        query.company_id,
        &row,
        transcript.as_ref(),
        &destinations,
        &query.search,
        query.page,
    );
    Ok(private(Html(pages::base_layout("Meeting", &content))))
}

async fn download(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Extension(sessions): Extension<Arc<SessionAuthority>>,
    headers: HeaderMap,
    Path((id, kind)): Path<(Uuid, String)>,
    Query(query): Query<DetailQuery>,
) -> AppResult<Response> {
    let runtime = runtime(&services)?;
    let actor = actor(&user, query.company_id);
    let meeting = scoped(actor, id);
    let (mime, name, bytes) = match kind.as_str() {
        "json" => (
            "application/json",
            "transcript.json",
            runtime
                .browser
                .read_export(actor, meeting, ExportKind::Json)
                .await?,
        ),
        "markdown" => (
            "text/markdown; charset=utf-8",
            "transcript.md",
            runtime
                .browser
                .read_export(actor, meeting, ExportKind::Markdown)
                .await?,
        ),
        "audio" => {
            let recovery = runtime.recovery.as_ref().ok_or_else(unavailable)?;
            let (format, bytes) = recovery.read(actor, meeting).await?;
            let (mime, extension) = format.mime_and_extension();
            let name = match extension {
                "wav" => "recording.wav",
                "webm" => "recording.webm",
                "mp4" => "recording.mp4",
                "mp3" => "recording.mp3",
                "ogg" => "recording.ogg",
                "flac" => "recording.flac",
                _ => return Err(unavailable()),
            };
            (mime, name, bytes.to_vec())
        }
        _ => return Err(unavailable()),
    };
    session_live(&sessions, &headers, &user).await?;
    Ok(private((
        [
            (header::CONTENT_TYPE, mime.to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        bytes,
    )))
}

async fn snapshot(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Extension(sessions): Extension<Arc<SessionAuthority>>,
    headers: HeaderMap,
    Path((company, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Response> {
    let actor = actor(&user, company);
    let row = runtime(&services)?
        .browser
        .store
        .meeting(actor, scoped(actor, id))
        .await?;
    session_live(&sessions, &headers, &user).await?;
    Ok(private(Json(row)))
}

async fn remove(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path((company, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Response> {
    let actor = actor(&user, company);
    let receipt = runtime(&services)?
        .deletion
        .store
        .request(actor, scoped(actor, id))
        .await?;
    Ok(private((StatusCode::ACCEPTED, Json(receipt))))
}

async fn erasure_status(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path((company, id, operation)): Path<(Uuid, Uuid, Uuid)>,
) -> AppResult<Response> {
    let actor = actor(&user, company);
    let receipt = runtime(&services)?
        .deletion
        .store
        .status(actor, scoped(actor, id), operation)
        .await?;
    Ok(private(Json(receipt)))
}

async fn share(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path((company, id)): Path<(Uuid, Uuid)>,
    Json(target): Json<MeetingTarget>,
) -> AppResult<Response> {
    let actor = actor(&user, company);
    let receipt = runtime(&services)?
        .admission
        .share_completed(actor, scoped(actor, id), target)
        .await?;
    Ok(private((StatusCode::ACCEPTED, Json(receipt))))
}
