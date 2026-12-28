mod workspace;

use std::{sync::Arc, time::Duration};

use axum::{
    Form, Json, Router,
    body::to_bytes,
    extract::{DefaultBodyLimit, FromRef, FromRequestParts, Path, Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post, put},
};
use secrecy::SecretString;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    adapters::http::auth::AuthenticatedUser,
    app_error::{AppError, AppResult},
    application::meetings::{
        MeetingRuntime, MeetingServices,
        calendar_sync::CalendarRuleInput,
        dispatch::{
            AdmissionSource, AdmitMeeting, JoinCommand, JoinConfirmation, MeetingActor,
            MeetingTarget, ProviderCredentials, RecordingMode, SettingsChange,
        },
        in_person::{CHUNK_BYTES, FinishRecording, UploadTarget},
        ports::MeetingProviderKind,
    },
    domain::workflow::CompanyId,
    entities::meeting::{MeetingJoinUrl, MeetingSessionId, ScopedMeeting},
};

pub(crate) fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<MeetingServices>: FromRef<S>,
    AuthenticatedUser: FromRequestParts<S>,
{
    Router::new()
        .route("/api/companies/{company_id}/meetings", post(dispatch))
        .route(
            "/api/companies/{company_id}/meetings/settings",
            get(settings).put(update_settings),
        )
        .route(
            "/api/companies/{company_id}/meetings/{meeting_id}/leave",
            post(leave),
        )
        .route(
            "/api/companies/{company_id}/meetings/recordings",
            post(start_recording),
        )
        .route(
            "/api/companies/{company_id}/meetings/{meeting_id}/audio/{seq}",
            put(upload_chunk),
        )
        .route(
            "/api/companies/{company_id}/meetings/{meeting_id}/finish",
            post(finish),
        )
        .route(
            "/api/companies/{company_id}/meetings/{meeting_id}/cancel",
            post(cancel),
        )
        .route(
            "/api/companies/{company_id}/meetings/calendar-rules",
            post(configure_calendar),
        )
        .route(
            "/api/companies/{company_id}/meetings/calendar-rules/{rule_id}/revoke",
            post(revoke_calendar),
        )
        .route(
            "/api/companies/{company_id}/meetings/confirmations/{id}",
            post(confirm),
        )
        .route(
            "/ui/meetings/{company_id}/confirmations/{id}",
            get(confirmation_page).post(confirm_form),
        )
        .merge(workspace::router())
        .layer(DefaultBodyLimit::max(32 * 1024))
}

pub(super) fn actor(user: &AuthenticatedUser, company: Uuid) -> MeetingActor {
    MeetingActor {
        company: CompanyId::new(company),
        user: user.id,
    }
}

fn scoped(actor: MeetingActor, id: Uuid) -> ScopedMeeting {
    ScopedMeeting {
        company: actor.company,
        session: MeetingSessionId::new(id),
    }
}

pub(super) fn required_key(headers: &HeaderMap) -> AppResult<Uuid> {
    headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| Uuid::parse_str(value).ok())
        .filter(|value| !value.is_nil())
        .ok_or_else(|| AppError::BadRequest("A valid Idempotency-Key UUID is required.".into()))
}

fn runtime(services: &MeetingServices) -> AppResult<&MeetingRuntime> {
    services
        .runtime
        .as_deref()
        .ok_or_else(|| AppError::ServiceUnavailable("Meetings are unavailable.".into()))
}

pub(super) fn private(response: impl IntoResponse) -> Response {
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        response,
    )
        .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoteMeeting {
    target: MeetingTarget,
    title: String,
    consent_confirmed: bool,
    join_url: SecretString,
}

async fn dispatch(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path(company): Path<Uuid>,
    headers: HeaderMap,
    Json(body): Json<RemoteMeeting>,
) -> AppResult<Response> {
    use secrecy::ExposeSecret;
    let join = MeetingJoinUrl::parse(body.join_url.expose_secret())
        .map_err(|_| AppError::BadRequest("Provide a supported meeting link.".into()))?;
    let result = runtime(&services)?
        .admission
        .create(AdmitMeeting {
            actor: actor(&user, company),
            target: body.target,
            key: required_key(&headers)?,
            title: body.title,
            consent_confirmed: body.consent_confirmed,
            source: AdmissionSource::Bot(join),
        })
        .await?;
    Ok(private((StatusCode::ACCEPTED, Json(result))))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordMeeting {
    target: MeetingTarget,
    title: String,
    consent_confirmed: bool,
    capture: CaptureMode,
}

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum CaptureMode {
    Microphone,
    File { bytes: u64 },
}

async fn start_recording(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path(company): Path<Uuid>,
    headers: HeaderMap,
    Json(body): Json<RecordMeeting>,
) -> AppResult<Response> {
    let source = AdmissionSource::Recording(match body.capture {
        CaptureMode::Microphone => RecordingMode::Microphone,
        CaptureMode::File { bytes } => RecordingMode::File { bytes },
    });
    let result = runtime(&services)?
        .admission
        .create(AdmitMeeting {
            actor: actor(&user, company),
            target: body.target,
            key: required_key(&headers)?,
            title: body.title,
            consent_confirmed: body.consent_confirmed,
            source,
        })
        .await?;
    Ok(private((StatusCode::ACCEPTED, Json(result))))
}

async fn upload_chunk(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path((company, id, sequence)): Path<(Uuid, Uuid, u32)>,
    request: Request,
) -> AppResult<Response> {
    let actor = actor(&user, company);
    let target = UploadTarget {
        actor,
        meeting: scoped(actor, id),
        sequence,
    };
    let capture = &runtime(&services)?.capture;
    capture.preflight(target).await?;
    if request
        .headers()
        .get(axum::http::header::CONTENT_LENGTH)
        .is_some_and(|value| {
            value
                .to_str()
                .ok()
                .and_then(|text| text.parse::<u64>().ok())
                .is_none_or(|length| length > CHUNK_BYTES as u64)
        })
    {
        return Ok(private((
            StatusCode::PAYLOAD_TOO_LARGE,
            "The recording chunk exceeds 1 MiB.",
        )));
    }
    let bytes = match tokio::time::timeout(
        Duration::from_secs(30),
        to_bytes(request.into_body(), CHUNK_BYTES),
    )
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(_)) => {
            return Ok(private((
                StatusCode::PAYLOAD_TOO_LARGE,
                "The recording chunk could not be read within 1 MiB.",
            )));
        }
        Err(_) => {
            return Ok(private((
                StatusCode::REQUEST_TIMEOUT,
                "The recording chunk timed out.",
            )));
        }
    };
    Ok(private(Json(capture.upload(target, bytes.to_vec()).await?)))
}

async fn finish(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path((company, id)): Path<(Uuid, Uuid)>,
    Json(body): Json<FinishRecording>,
) -> AppResult<Response> {
    let actor = actor(&user, company);
    let result = runtime(&services)?
        .capture
        .finish(actor, scoped(actor, id), body)
        .await?;
    Ok(private((StatusCode::ACCEPTED, Json(result))))
}

async fn leave(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path((company, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Response> {
    let actor = actor(&user, company);
    let result = runtime(&services)?
        .admission
        .leave(actor, scoped(actor, id))
        .await?;
    Ok(private((StatusCode::ACCEPTED, Json(result))))
}

async fn cancel(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path((company, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Response> {
    let actor = actor(&user, company);
    let result = runtime(&services)?
        .capture
        .cancel(actor, scoped(actor, id))
        .await?;
    Ok(private((StatusCode::ACCEPTED, Json(result))))
}

async fn settings(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path(company): Path<Uuid>,
) -> AppResult<Response> {
    Ok(private(Json(
        runtime(&services)?
            .admission
            .settings(actor(&user, company))
            .await?,
    )))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MeetingSettingsPut {
    expected_revision: i64,
    enabled: bool,
    remote_enabled: bool,
    in_person_enabled: bool,
    max_concurrent_meetings: i32,
    max_meeting_duration_minutes: i32,
    default_bot_display_name: String,
    credentials: Option<SecretCredentials>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretCredentials {
    kind: MeetingProviderKind,
    api_key: SecretString,
    webhook_secret: SecretString,
}

async fn update_settings(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path(company): Path<Uuid>,
    Json(body): Json<MeetingSettingsPut>,
) -> AppResult<Response> {
    let result = runtime(&services)?
        .admission
        .change_settings(
            actor(&user, company),
            SettingsChange {
                expected_revision: body.expected_revision,
                enabled: body.enabled,
                remote_enabled: body.remote_enabled,
                in_person_enabled: body.in_person_enabled,
                max_concurrent_meetings: body.max_concurrent_meetings,
                max_meeting_duration_minutes: body.max_meeting_duration_minutes,
                default_bot_display_name: body.default_bot_display_name,
                credentials: body.credentials.map(|value| ProviderCredentials {
                    kind: value.kind,
                    api_key: value.api_key,
                    webhook_secret: value.webhook_secret,
                }),
            },
        )
        .await?;
    Ok(private(Json(result)))
}

async fn configure_calendar(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path(company): Path<Uuid>,
    Json(body): Json<CalendarRuleInput>,
) -> AppResult<Response> {
    let result = runtime(&services)?
        .calendar_authorizations
        .configure(actor(&user, company), body)
        .await?;
    Ok(private(Json(result)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Revision {
    revision: i64,
}

async fn revoke_calendar(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path((company, rule)): Path<(Uuid, Uuid)>,
    Json(body): Json<Revision>,
) -> AppResult<Response> {
    runtime(&services)?
        .calendar_authorizations
        .revoke(actor(&user, company), rule, body.revision)
        .await?;
    Ok(private(StatusCode::NO_CONTENT))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirmation {
    consent_confirmed: bool,
}

async fn confirm(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path((company, id)): Path<(Uuid, Uuid)>,
    Json(body): Json<Confirmation>,
) -> AppResult<Response> {
    let result = runtime(&services)?
        .admission
        .confirm(actor(&user, company), id, body.consent_confirmed)
        .await?;
    Ok(private((StatusCode::ACCEPTED, Json(result))))
}

fn confirmation_path(company: Uuid, id: Uuid) -> String {
    format!("/ui/meetings/{company}/confirmations/{id}")
}

fn disclosure(confirmation: JoinConfirmation) -> &'static str {
    if confirmation.target.channel_id.is_some() {
        "The recording will be shared with authorized viewers of this Desk or Room."
    } else {
        "The recording will be visible only to you."
    }
}

async fn confirmation_page(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path((company, id)): Path<(Uuid, Uuid)>,
) -> AppResult<Response> {
    let confirmation = runtime(&services)?
        .admission
        .confirmation(actor(&user, company), id)
        .await?;
    let action = confirmation_path(company, id);
    let visibility = disclosure(confirmation);
    Ok(private(Html(format!(
        "<!doctype html><html lang=\"en\"><title>Confirm recording</title><main hx-history=\"false\"><h1>Confirm recording</h1><p>{visibility}</p><form action=\"{action}\" method=\"post\"><label><input type=\"checkbox\" required name=\"consent_confirmed\" value=\"true\">Everyone present has been told about the recording and agreed to it.</label><button type=\"submit\">Confirm recording</button></form></main></html>"
    ))))
}

async fn confirm_form(
    user: AuthenticatedUser,
    State(services): State<Arc<MeetingServices>>,
    Path((company, id)): Path<(Uuid, Uuid)>,
    Form(body): Form<Confirmation>,
) -> AppResult<Response> {
    runtime(&services)?
        .admission
        .confirm(actor(&user, company), id, body.consent_confirmed)
        .await?;
    Ok(private((
        StatusCode::ACCEPTED,
        Html("<p hx-history=\"false\">Meeting request accepted.</p>"),
    )))
}

pub(super) async fn propose_command(
    meeting_runtime: Option<&MeetingRuntime>,
    actor: MeetingActor,
    target: MeetingTarget,
    key: Uuid,
    join: AppResult<MeetingJoinUrl>,
) -> AppResult<JoinConfirmation> {
    let join = join?;
    let meetings = meeting_runtime
        .ok_or_else(|| AppError::ServiceUnavailable("Meetings are unavailable.".into()))?;
    meetings
        .admission
        .propose(JoinCommand {
            actor,
            target,
            key,
            join,
        })
        .await
}

pub(super) fn confirmation_card(actor: MeetingActor, confirmation: JoinConfirmation) -> Response {
    let action = confirmation_path(actor.company.as_uuid(), confirmation.id);
    let visibility = disclosure(confirmation);
    private(Html(format!(
        "<section id=\"detail-pane\" hx-history=\"false\"><p>Confirm that everyone present has agreed to be recorded.</p><p>{visibility}</p><a href=\"{action}\">Review and confirm</a></section>"
    )))
}

pub(super) fn command_refusal(error: AppError) -> Response {
    let reason = match error {
        AppError::BadRequest(_) => "Provide one supported meeting link after /join-meeting.",
        AppError::NotFound(_) | AppError::Forbidden(_) => "Meeting commands are unavailable here.",
        AppError::Conflict(_) => "Reload the form to open another meeting request.",
        _ => "The meeting request could not be opened.",
    };
    private(Html(format!(
        "<section id=\"detail-pane\" hx-history=\"false\"><p>{reason}</p></section>"
    )))
}
