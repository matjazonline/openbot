//! `/ui/rooms` (09R-P05-D1 r4 D1.2, D1.7, D1.8): the rooms list, creation, settings, roster,
//! automation actor and deletion, the composer's member directory, and pausing a room thread.
//!
//! The company is the `company_id` query parameter on every route. Every mutation goes through
//! the existing `ChannelUseCases` operation, which re-reads the room by `(company_id, id)` and
//! re-authorizes; a room the caller may not see answers not found.
use std::sync::Arc;

use axum::{
    Router,
    extract::{FromRef, FromRequestParts, Path, Query},
    http::request::Parts,
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use axum_extra::extract::Form;
use serde::Deserialize;
use tracing::instrument;
use uuid::Uuid;

use crate::adapters::http::auth::{AuthError, AuthenticatedUser};
use crate::adapters::http::pages::{self, FragmentSwap};
use crate::app_error::{AppError, AppResult};
use crate::application::ports::channel::{ChannelWrite, RoomCreate, RoomRosterChange};
use crate::entities::channel::Channel;
use crate::entities::company::CompanyAccess;
use crate::entities::department::{ArchivedUnits, DepartmentId};
use crate::entities::transport::PrincipalId;
use crate::entities::user::Viewer;
use crate::entities::value_objects::EmailAddress;
use crate::infra::config::AppConfig;
use crate::use_cases::channel::ChannelUseCases;
use crate::use_cases::company::CompanyUseCases;
use crate::use_cases::company_invite::CompanyInviteUseCases;
use crate::use_cases::department::DepartmentUseCases;
use crate::use_cases::thread::ThreadUseCases;
use crate::use_cases::user::UserUseCases;

use super::ui::{load_account, load_readable_company, workspace_user};

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Rooms: FromRequestParts<S>,
{
    Router::new()
        .route("/ui/rooms", get(rooms_page).post(create_room))
        .route("/ui/rooms/new", get(create_page))
        .route("/ui/rooms/{room_id}", get(settings_page))
        .route("/ui/rooms/{room_id}/settings", post(save_settings))
        .route("/ui/rooms/{room_id}/members", post(add_member))
        .route("/ui/rooms/{room_id}/members/remove", post(remove_member))
        .route("/ui/rooms/{room_id}/members/directory", get(directory))
        .route("/ui/rooms/{room_id}/actor", post(set_actor))
        .route("/ui/rooms/{room_id}/delete", post(delete_room))
        .route(
            "/ui/rooms/{room_id}/threads/{thread_id}/pause",
            post(pause_thread),
        )
        .route(
            "/ui/rooms/{room_id}/threads/{thread_id}/resume",
            post(resume_thread),
        )
}

#[derive(Debug, Clone, Deserialize)]
pub struct CompanyQuery {
    pub company_id: Uuid,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ListQuery {
    pub company_id: Option<Uuid>,
    pub department_id: Option<String>,
}

/// The use cases and the caller every room handler starts from.
pub struct Rooms {
    company_use_cases: Arc<CompanyUseCases>,
    channel_use_cases: Arc<ChannelUseCases>,
    department_use_cases: Arc<DepartmentUseCases>,
    invite_use_cases: Arc<CompanyInviteUseCases>,
    thread_use_cases: Arc<ThreadUseCases>,
    user_use_cases: Arc<UserUseCases>,
    config: Arc<AppConfig>,
    user_id: Uuid,
    viewer: Viewer,
}

impl<S> FromRequestParts<S> for Rooms
where
    S: Send + Sync,
    Arc<CompanyUseCases>: FromRef<S>,
    Arc<ChannelUseCases>: FromRef<S>,
    Arc<DepartmentUseCases>: FromRef<S>,
    Arc<CompanyInviteUseCases>: FromRef<S>,
    Arc<ThreadUseCases>: FromRef<S>,
    Arc<UserUseCases>: FromRef<S>,
    Arc<AppConfig>: FromRef<S>,
{
    type Rejection = AuthError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let user = AuthenticatedUser::from_request_parts(parts, state).await?;
        let viewer = Viewer::from_request_parts(parts, state).await?;
        Ok(Self {
            company_use_cases: FromRef::from_ref(state),
            channel_use_cases: FromRef::from_ref(state),
            department_use_cases: FromRef::from_ref(state),
            invite_use_cases: FromRef::from_ref(state),
            thread_use_cases: FromRef::from_ref(state),
            user_use_cases: FromRef::from_ref(state),
            config: FromRef::from_ref(state),
            user_id: user.id,
            viewer,
        })
    }
}

fn room_not_found() -> AppError {
    AppError::NotFound("Room not found".into())
}

impl Rooms {
    async fn company(&self, company_id: Uuid) -> AppResult<CompanyAccess> {
        self.company_use_cases
            .readable_company(self.user_id, company_id)
            .await
    }

    /// A room of the company whose unit the caller manages: what the settings routes require.
    async fn managed_room(&self, company_id: Uuid, room_id: Uuid) -> AppResult<Channel> {
        match self
            .channel_use_cases
            .get_company_channel(self.user_id, company_id, room_id)
            .await
        {
            Ok(Some(room)) if room.is_room() => Ok(room),
            Ok(_) | Err(AppError::NotFound(_) | AppError::Forbidden(_)) => Err(room_not_found()),
            Err(error) => Err(error),
        }
    }

    async fn shell_user<'a>(
        &self,
        account: &'a crate::entities::user::User,
        email: &'a EmailAddress,
        access: &CompanyAccess,
    ) -> pages::MailboxUser<'a> {
        workspace_user(account, email, &self.config).with_company_access(access)
    }

    async fn settings_response(
        &self,
        access: &CompanyAccess,
        room: &Channel,
        error: Option<&str>,
    ) -> AppResult<Response> {
        let company = &access.company;
        let account = load_account(&self.user_use_cases, self.user_id).await?;
        let email = EmailAddress::from(account.email.as_str());
        let user = self.shell_user(&account, &email, access).await;
        let departments = self
            .department_use_cases
            .visible_departments(self.user_id, company.id, ArchivedUnits::Include)
            .await?;
        let members = self
            .channel_use_cases
            .room_members(&self.viewer, company.id, room.id)
            .await?;
        let (choices, _) = self
            .department_use_cases
            .principal_choices(
                self.user_id,
                company.id,
                crate::application::ports::department::ChoiceAgents::All,
            )
            .await?;
        let candidates: Vec<_> = choices
            .into_iter()
            .filter(|choice| {
                !members
                    .iter()
                    .any(|member| member.principal_id == choice.principal_id)
            })
            .collect();
        let actor_choices = self.actor_choices(access).await?;
        let readable = self
            .channel_use_cases
            .get_readable_channel(&self.viewer, company.id, room.id)
            .await?
            .is_some();
        let html = pages::room_settings_page(&pages::RoomSettingsPage {
            user: &user,
            company,
            app_domain_name: &self.config.app_domain_name,
            room,
            unit: departments
                .iter()
                .find(|unit| unit.id == room.department_id),
            members: &members,
            candidates: &candidates,
            actor_choices: &actor_choices,
            readable,
            error,
        });
        Ok(Html(html).into_response())
    }

    /// Who the caller may name as the automation actor: the owner names any team member, anyone
    /// else only themself (the run-as rule persistence rechecks).
    async fn actor_choices(&self, access: &CompanyAccess) -> AppResult<Vec<pages::ActorChoice>> {
        let mut members = self
            .invite_use_cases
            .list_company_team_members(self.user_id, access.company.id)
            .await?;
        if !access.membership.is_owner() {
            members.retain(|member| member.user_id == self.user_id);
        }
        Ok(members
            .into_iter()
            .map(|member| pages::ActorChoice {
                user_id: member.user_id,
                label: member
                    .username
                    .or(member.email)
                    .unwrap_or_else(|| "Team member".into()),
            })
            .collect())
    }

    fn settings_url(company_id: Uuid, room_id: Uuid) -> String {
        format!("/ui/rooms/{room_id}?company_id={company_id}")
    }

    /// After a settings mutation: back to the page, or the page with the refusal named.
    async fn after_mutation(
        &self,
        access: &CompanyAccess,
        room: &Channel,
        result: AppResult<()>,
        setting: &str,
    ) -> AppResult<Response> {
        match result {
            Ok(()) => {
                Ok(Redirect::to(&Self::settings_url(access.company.id, room.id)).into_response())
            }
            Err(error) if is_configuration_error(&error) => {
                let message = format!("{setting}: {}", refusal_text(&error));
                self.settings_response(access, room, Some(&message)).await
            }
            Err(error) => Err(error),
        }
    }
}

/// A refusal the person can act on, shown on the form rather than as an error page.
fn is_configuration_error(error: &AppError) -> bool {
    matches!(
        error,
        AppError::BadRequest(_)
            | AppError::Conflict(_)
            | AppError::ResourceOutsideUnit(_)
            | AppError::RoomStepUnsupported
            | AppError::UnitArchived
    )
}

fn refusal_text(error: &AppError) -> String {
    match error {
        AppError::UnitArchived => "the room's department is archived".into(),
        // The refusal's own words, without the error kind. They are shown as written: the shared
        // validation words them by kind where it builds them, and a sentence quoting what the
        // person typed is never rewritten (09R-P05-B1-R1-F5).
        AppError::BadRequest(message) | AppError::Conflict(message) => message.clone(),
        other => other.to_string(),
    }
}

/// GET /ui/rooms - The rooms the caller may read or whose unit they manage (Protected).
#[instrument(skip_all)]
async fn rooms_page(rooms: Rooms, Query(query): Query<ListQuery>) -> AppResult<Response> {
    let account = load_account(&rooms.user_use_cases, rooms.user_id).await?;
    let email = EmailAddress::from(account.email.as_str());
    let (_, selected) =
        load_readable_company(&rooms.company_use_cases, rooms.user_id, query.company_id).await?;
    let Some(access) = selected else {
        let user = workspace_user(&account, &email, &rooms.config);
        return Ok(Html(pages::mailbox_no_company_page(&user)).into_response());
    };
    let user = rooms.shell_user(&account, &email, &access).await;
    let company = &access.company;
    let rows = rooms
        .channel_use_cases
        .list_room_rows(&rooms.viewer, company.id)
        .await?;
    let departments = rooms
        .department_use_cases
        .visible_departments(rooms.user_id, company.id, ArchivedUnits::Include)
        .await?;
    let list: Vec<pages::RoomListRow<'_>> = rows
        .iter()
        .map(|row| pages::RoomListRow {
            room: &row.channel,
            managed: row.managed,
            readable: row.readable,
            members: row.members,
        })
        .collect();
    let filter = query
        .department_id
        .as_deref()
        .filter(|value| !value.is_empty())
        .map(|value| {
            value
                .parse::<Uuid>()
                .map(DepartmentId::new)
                .map_err(|_| AppError::BadRequest("Invalid department".into()))
        })
        .transpose()?;
    Ok(Html(pages::rooms_page(&pages::RoomsPage {
        user: &user,
        company,
        app_domain_name: &rooms.config.app_domain_name,
        rows: &list,
        departments: &departments,
        filter,
        can_create: user.administers_units,
    }))
    .into_response())
}

/// GET /ui/rooms/new - The create form (Protected; a unit manager).
#[instrument(skip_all)]
async fn create_page(rooms: Rooms, Query(query): Query<CompanyQuery>) -> AppResult<Response> {
    let access = rooms.company(query.company_id).await?;
    create_form(&rooms, &access, &pages::RoomDraft::default(), None).await
}

async fn create_form(
    rooms: &Rooms,
    access: &CompanyAccess,
    draft: &pages::RoomDraft,
    error: Option<&str>,
) -> AppResult<Response> {
    let company = &access.company;
    let account = load_account(&rooms.user_use_cases, rooms.user_id).await?;
    let email = EmailAddress::from(account.email.as_str());
    let user = rooms.shell_user(&account, &email, access).await;
    // The live units the caller manages: where they may create a room.
    let units: Vec<_> = rooms
        .department_use_cases
        .list_departments(rooms.user_id, company.id, ArchivedUnits::Exclude)
        .await?;
    if units.is_empty() {
        return Err(AppError::NotFound("Page not found".into()));
    }
    let (choices, cut) = rooms
        .department_use_cases
        .principal_choices(
            rooms.user_id,
            company.id,
            crate::application::ports::department::ChoiceAgents::All,
        )
        .await?;
    Ok(Html(pages::room_create_page(&pages::RoomCreatePage {
        user: &user,
        company,
        app_domain_name: &rooms.config.app_domain_name,
        units: &units,
        choices: &choices,
        choices_cut: cut,
        draft,
        error,
    }))
    .into_response())
}

#[derive(Debug, Deserialize)]
pub struct CreateForm {
    pub name: String,
    pub slug: String,
    pub department_id: Uuid,
    #[serde(default)]
    pub members: Vec<Uuid>,
}

/// POST /ui/rooms - Create a room (Protected; a manager of the owning unit).
#[instrument(skip_all)]
async fn create_room(
    rooms: Rooms,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<CreateForm>,
) -> AppResult<Response> {
    let access = rooms.company(query.company_id).await?;
    let draft = pages::RoomDraft {
        name: form.name.clone(),
        slug: form.slug.clone(),
        department_id: Some(DepartmentId::new(form.department_id)),
        members: form.members.iter().copied().map(PrincipalId::new).collect(),
    };
    let room = RoomCreate {
        settings: ChannelWrite {
            name: form.name.trim().to_owned(),
            description: None,
            slug: form.slug.trim().to_owned(),
            alias_slugs: Vec::new(),
            participant_emails: None,
            enabled: true,
            add_3rd_party: false,
            created_by: None,
            department_id: Some(DepartmentId::new(form.department_id)),
        },
        members: draft.members.clone(),
    };
    match rooms
        .channel_use_cases
        .create_room(rooms.user_id, access.company.id, room)
        .await
    {
        Ok(room) => {
            Ok(Redirect::to(&Rooms::settings_url(access.company.id, room.id)).into_response())
        }
        Err(error) if is_configuration_error(&error) => {
            let message = format!("The room was not created: {}", refusal_text(&error));
            create_form(&rooms, &access, &draft, Some(&message)).await
        }
        Err(error) => Err(error),
    }
}

/// GET /ui/rooms/{room_id} - One room's settings (Protected; a manager of its unit).
#[instrument(skip_all)]
async fn settings_page(
    rooms: Rooms,
    Path(room_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Response> {
    let access = rooms.company(query.company_id).await?;
    let room = rooms.managed_room(access.company.id, room_id).await?;
    rooms.settings_response(&access, &room, None).await
}

#[derive(Debug, Deserialize)]
pub struct SettingsForm {
    pub name: String,
    pub slug: String,
    #[serde(default)]
    pub enabled: Option<String>,
}

/// POST /ui/rooms/{room_id}/settings - Save name, address and whether it accepts posts.
#[instrument(skip_all)]
async fn save_settings(
    rooms: Rooms,
    Path(room_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<SettingsForm>,
) -> AppResult<Response> {
    let access = rooms.company(query.company_id).await?;
    let room = rooms.managed_room(access.company.id, room_id).await?;
    let write = ChannelWrite {
        name: form.name.trim().to_owned(),
        description: room.description.clone(),
        slug: form.slug.trim().to_owned(),
        alias_slugs: room
            .alias_slugs
            .iter()
            .map(|slug| slug.to_string())
            .collect(),
        participant_emails: None,
        enabled: form.enabled.as_deref() == Some("true"),
        add_3rd_party: false,
        created_by: None,
        department_id: None,
    };
    let result = rooms
        .channel_use_cases
        .update_channel(rooms.user_id, access.company.id, room.id, write, false)
        .await
        .map(|_| ());
    rooms
        .after_mutation(&access, &room, result, "Settings")
        .await
}

#[derive(Debug, Deserialize)]
pub struct MemberForm {
    pub principal_id: Uuid,
}

/// POST /ui/rooms/{room_id}/members - Add one member.
#[instrument(skip_all)]
async fn add_member(
    rooms: Rooms,
    Path(room_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<MemberForm>,
) -> AppResult<Response> {
    roster_change(
        rooms,
        room_id,
        query.company_id,
        RoomRosterChange::Add(PrincipalId::new(form.principal_id)),
    )
    .await
}

/// POST /ui/rooms/{room_id}/members/remove - Remove one member.
#[instrument(skip_all)]
async fn remove_member(
    rooms: Rooms,
    Path(room_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<MemberForm>,
) -> AppResult<Response> {
    roster_change(
        rooms,
        room_id,
        query.company_id,
        RoomRosterChange::Remove(PrincipalId::new(form.principal_id)),
    )
    .await
}

async fn roster_change(
    rooms: Rooms,
    room_id: Uuid,
    company_id: Uuid,
    change: RoomRosterChange,
) -> AppResult<Response> {
    let access = rooms.company(company_id).await?;
    let room = rooms.managed_room(access.company.id, room_id).await?;
    let result = rooms
        .channel_use_cases
        .change_room_roster(rooms.user_id, access.company.id, room.id, change)
        .await;
    rooms
        .after_mutation(&access, &room, result, "Members")
        .await
}

#[derive(Debug, Deserialize)]
pub struct ActorForm {
    pub run_as: Uuid,
}

/// POST /ui/rooms/{room_id}/actor - Name the room's automation actor.
#[instrument(skip_all)]
async fn set_actor(
    rooms: Rooms,
    Path(room_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<ActorForm>,
) -> AppResult<Response> {
    let access = rooms.company(query.company_id).await?;
    let room = rooms.managed_room(access.company.id, room_id).await?;
    let result = rooms
        .channel_use_cases
        .set_room_agent_actor(rooms.user_id, access.company.id, room.id, form.run_as)
        .await;
    rooms
        .after_mutation(&access, &room, result, "Automation actor")
        .await
}

/// POST /ui/rooms/{room_id}/delete - Delete a room through the generic channel path (p01).
#[instrument(skip_all)]
async fn delete_room(
    rooms: Rooms,
    Path(room_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Response> {
    let access = rooms.company(query.company_id).await?;
    let room = rooms.managed_room(access.company.id, room_id).await?;
    match rooms
        .channel_use_cases
        .delete_channel(rooms.user_id, access.company.id, room.id)
        .await
    {
        Ok(()) => Ok(
            Redirect::to(&format!("/ui/rooms?company_id={}", access.company.id)).into_response(),
        ),
        Err(error) if is_configuration_error(&error) => {
            let message = format!("The room was not deleted: {}", refusal_text(&error));
            rooms
                .settings_response(&access, &room, Some(&message))
                .await
        }
        Err(error) => Err(error),
    }
}

#[derive(Debug, Deserialize)]
pub struct DirectoryQuery {
    pub company_id: Uuid,
    #[serde(default)]
    pub q: String,
    pub after: Option<String>,
}

/// GET /ui/rooms/{room_id}/members/directory - One page of the composer's member list (D1.7).
#[instrument(skip_all)]
async fn directory(
    rooms: Rooms,
    Path(room_id): Path<Uuid>,
    Query(query): Query<DirectoryQuery>,
) -> AppResult<Html<String>> {
    let (entries, next) = rooms
        .thread_use_cases
        .room_member_directory(
            &rooms.viewer,
            query.company_id,
            room_id,
            &query.q,
            query.after.as_deref(),
        )
        .await?;
    Ok(Html(pages::room_directory_fragment(
        room_id,
        &entries,
        next.as_deref(),
    )))
}

#[derive(Debug, Deserialize)]
pub struct PauseForm {
    pub company_id: Uuid,
}

/// POST /ui/rooms/{room_id}/threads/{thread_id}/pause - Pause agent work on a room thread.
#[instrument(skip_all)]
async fn pause_thread(
    rooms: Rooms,
    Path((room_id, thread_id)): Path<(Uuid, Uuid)>,
    Form(form): Form<PauseForm>,
) -> AppResult<Html<String>> {
    let result = rooms
        .channel_use_cases
        .pause_room_thread(rooms.user_id, form.company_id, room_id, thread_id)
        .await;
    pause_banner(&rooms, form.company_id, room_id, thread_id, result).await
}

/// POST /ui/rooms/{room_id}/threads/{thread_id}/resume - Accept agent requests again.
#[instrument(skip_all)]
async fn resume_thread(
    rooms: Rooms,
    Path((room_id, thread_id)): Path<(Uuid, Uuid)>,
    Form(form): Form<PauseForm>,
) -> AppResult<Html<String>> {
    let result = rooms
        .channel_use_cases
        .resume_room_thread(rooms.user_id, form.company_id, room_id, thread_id)
        .await;
    pause_banner(&rooms, form.company_id, room_id, thread_id, result).await
}

/// The banner after a pause or resume: its new state, or the refusal on it. A caller who may not
/// read the room gets not found from the read.
async fn pause_banner(
    rooms: &Rooms,
    company_id: Uuid,
    room_id: Uuid,
    thread_id: Uuid,
    result: AppResult<()>,
) -> AppResult<Html<String>> {
    let error = match result {
        Ok(()) => None,
        Err(error) if is_configuration_error(&error) => Some(refusal_text(&error)),
        Err(error) => return Err(error),
    };
    let scope = crate::use_cases::thread::ThreadReadScope {
        inbox: crate::use_cases::thread::InboxReadScope {
            company_id,
            target: crate::entities::address::AddressTarget::Desk(room_id),
        },
        thread_id,
    };
    let parts = rooms
        .thread_use_cases
        .room_thread_parts(&rooms.viewer, scope)
        .await?;
    Ok(Html(pages::room_pause_banner(
        &pages::RoomPauseScope {
            company_id,
            room_id,
            thread_id,
        },
        &parts,
        error.as_deref(),
        FragmentSwap::Inline,
    )))
}
