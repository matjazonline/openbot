//! `/ui/channels` — the Channels workspace: the mailbox shell with the channel list configured
//! rather than read.
//!
//! The shell, the company scoping and the form parsing are all shared: chrome comes from
//! [`crate::adapters::http::pages::ui_shell`], the company from [`super::ui::load_managed_company`],
//! and every field is parsed by the same helpers the classic Channels page uses, so the two UIs
//! cannot drift on what a submitted channel means.

use std::sync::Arc;

use axum::{
    Form, Router,
    extract::{FromRequestParts, Path, Query},
    http::request::Parts,
    response::{Html, IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use tracing::instrument;
use uuid::Uuid;

use crate::adapters::http::auth::AuthError;
use crate::adapters::http::auth::AuthenticatedUser;
use crate::adapters::http::pages;
use crate::app_error::AppError;
use crate::app_error::AppResult;
use crate::application::ports::channel::ChannelWrite;
use crate::entities::channel::Channel;
use crate::entities::company::Company;
use crate::entities::company::CompanyAccess;
use crate::entities::department::{Department, DepartmentId};
use crate::entities::schedule::ChannelSchedule;
use crate::entities::user::Viewer;
use crate::entities::value_objects::EmailAddress;
use crate::infra::config::AppConfig;
use crate::use_cases::channel::ChannelUseCases;
use crate::use_cases::company::CompanyUseCases;
use crate::use_cases::schedule::ScheduleUseCases;
use crate::use_cases::user::UserUseCases;

use super::{
    channel::{ChannelForm, parse_list_form, parse_text_form, slugify},
    ui::{load_account, load_administered_company, workspace_user},
};

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Workspace: FromRequestParts<S>,
{
    Router::new()
        .route("/ui/channels", get(channels_page).post(create_channel))
        .route("/ui/channels/new", get(create_pane))
        .route("/ui/channels/close", get(close_pane))
        .route(
            "/ui/channels/{channel_id}",
            get(edit_pane).put(update_channel).delete(delete_channel),
        )
        .route(
            "/ui/channels/{channel_id}/chat-mirror",
            get(chat_mirror_card).put(update_chat_mirror),
        )
}

/// The email-mirror form: one free-text list of addresses.
#[derive(Debug, Clone, Deserialize)]
pub struct ChatMirrorForm {
    #[serde(default)]
    pub recipients: String,
}

/// GET /ui/channels/{channel_id}/chat-mirror - The desk's email-mirror card (Protected).
#[instrument(skip_all)]
async fn chat_mirror_card(
    workspace: Workspace,
    Path(channel_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let company = workspace.scoped_company(query.company_id).await?;
    let recipients = workspace
        .channel_use_cases
        .chat_mirror_recipients(workspace.user_id, company.id, channel_id)
        .await?;
    let recipients: Vec<String> = recipients
        .into_iter()
        .map(EmailAddress::into_string)
        .collect();
    Ok(Html(pages::chat_mirror_card(
        company.id,
        channel_id,
        &recipients,
        None,
        None,
    )))
}

/// PUT /ui/channels/{channel_id}/chat-mirror - Replace the desk's email-mirror recipients
/// (Protected). A refused list re-renders the card with the error and what was typed.
#[instrument(skip_all)]
async fn update_chat_mirror(
    workspace: Workspace,
    Path(channel_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<ChatMirrorForm>,
) -> AppResult<Html<String>> {
    let company = workspace.scoped_company(query.company_id).await?;
    let saved = workspace
        .channel_use_cases
        .set_chat_mirror_recipients(workspace.user_id, company.id, channel_id, &form.recipients)
        .await;
    let html = match saved {
        Ok(recipients) => {
            let recipients: Vec<String> = recipients
                .into_iter()
                .map(EmailAddress::into_string)
                .collect();
            let shown = recipients.join("\n");
            pages::chat_mirror_card(company.id, channel_id, &recipients, Some(&shown), None)
        }
        Err(AppError::BadRequest(message)) => {
            let current: Vec<String> = workspace
                .channel_use_cases
                .chat_mirror_recipients(workspace.user_id, company.id, channel_id)
                .await?
                .into_iter()
                .map(EmailAddress::into_string)
                .collect();
            pages::chat_mirror_card(
                company.id,
                channel_id,
                &current,
                Some(&form.recipients),
                Some(&message),
            )
        }
        Err(error) => return Err(error),
    };
    Ok(Html(html))
}

/// What the workspace has selected, all optional so `/ui/channels` alone is a valid entry point.
#[derive(Debug, Clone, Deserialize)]
pub struct WorkspaceQuery {
    pub company_id: Option<Uuid>,
    pub channel_id: Option<Uuid>,
    /// `?new=1` opens the create form instead of a channel's settings.
    pub new: Option<String>,
}

/// The company scope every fragment and every write carries, in the URL rather than the body so
/// the form itself stays exactly [`ChannelForm`].
/// A channel's schedules and the workflow bindings they may name, which the pane's schedules
/// card needs together.
#[derive(Debug, Clone, Default)]
struct ChannelAutomation {
    schedules: Vec<ChannelSchedule>,
    bindings: Vec<crate::use_cases::schedule::ScheduleBindingChoice>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CompanyQuery {
    pub company_id: Uuid,
}

const NO_SELECTION: &str = "Select a desk to configure it, or create a new one.";

/// The use cases and the caller every Channels handler starts from.
///
/// Extracted as one value rather than five `State`s per handler: each of these routes needs the
/// same set, and a handler's own parameters should be what makes it different from its siblings.
pub struct Workspace {
    company_use_cases: Arc<CompanyUseCases>,
    channel_use_cases: Arc<ChannelUseCases>,
    department_use_cases: Arc<crate::use_cases::department::DepartmentUseCases>,
    schedule_use_cases: Arc<ScheduleUseCases>,
    user_use_cases: Arc<UserUseCases>,
    config: Arc<AppConfig>,
    user_id: Uuid,
    viewer: Viewer,
}

impl<S> FromRequestParts<S> for Workspace
where
    S: Send + Sync,
    Arc<CompanyUseCases>: axum::extract::FromRef<S>,
    Arc<ChannelUseCases>: axum::extract::FromRef<S>,
    Arc<crate::use_cases::department::DepartmentUseCases>: axum::extract::FromRef<S>,
    Arc<ScheduleUseCases>: axum::extract::FromRef<S>,
    Arc<UserUseCases>: axum::extract::FromRef<S>,
    Arc<AppConfig>: axum::extract::FromRef<S>,
{
    type Rejection = AuthError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        use axum::extract::FromRef;
        let user = AuthenticatedUser::from_request_parts(parts, state).await?;
        let viewer = Viewer::from_request_parts(parts, state).await?;

        Ok(Self {
            company_use_cases: FromRef::from_ref(state),
            channel_use_cases: FromRef::from_ref(state),
            department_use_cases: FromRef::from_ref(state),
            schedule_use_cases: FromRef::from_ref(state),
            user_use_cases: FromRef::from_ref(state),
            config: FromRef::from_ref(state),
            user_id: user.id,
            viewer,
        })
    }
}

impl Workspace {
    /// The company a request is scoped to: one in which the caller manages at least one unit, so
    /// a guessed `company_id` cannot reach another company's desks. Each desk is then checked
    /// against its own department.
    async fn scoped_company(&self, company_id: Uuid) -> AppResult<Company> {
        Ok(self
            .company_use_cases
            .administered_company(self.user_id, company_id)
            .await?
            .company)
    }

    async fn view<'a>(&'a self, company: &'a Company) -> AppResult<ChannelSettingsView<'a>> {
        Ok(ChannelSettingsView {
            channel_use_cases: &self.channel_use_cases,
            schedule_use_cases: &self.schedule_use_cases,
            config: &self.config,
            user_id: self.user_id,
            viewer: &self.viewer,
            company,
            // The departments the caller manages: the groups and the destinations it may choose.
            departments: self
                .department_use_cases
                .list_departments(
                    self.user_id,
                    company.id,
                    crate::entities::department::ArchivedUnits::Include,
                )
                .await?,
        })
    }
}

/// GET /ui/channels - The Channels workspace for the selected company / channel (Protected).
#[instrument(skip_all)]
async fn channels_page(
    workspace: Workspace,
    Query(query): Query<WorkspaceQuery>,
) -> AppResult<Html<String>> {
    let account = load_account(&workspace.user_use_cases, workspace.user_id).await?;
    let account_email = EmailAddress::from(account.email.as_str());
    let workspace_user = workspace_user(&account, &account_email, &workspace.config);

    let (companies, company) = load_administered_company(
        &workspace.company_use_cases,
        workspace.user_id,
        query.company_id,
    )
    .await?;
    let Some(access) = company else {
        return Ok(Html(pages::mailbox_no_company_page(&workspace_user)));
    };
    let workspace_user = workspace_user.with_company_access(&access);
    let CompanyAccess { company, .. } = access;

    let view = workspace.view(&company).await?;
    let desks = view.channels().await?;
    // Landing on `/ui/channels` with no `channel_id` opens the first managed desk rather than an
    // empty pane. A desk the viewer may only read opens no settings pane.
    let selected = query
        .channel_id
        .and_then(|id| desks.managed().find(|channel| channel.id == id))
        .or_else(|| desks.managed().next());

    let selected_automation = match selected {
        Some(channel) => view.automation(channel.id).await?,
        None => ChannelAutomation::default(),
    };

    let creating = matches!(query.new.as_deref(), Some("1") | Some("true"));
    let pane_html = match (creating, selected) {
        (true, _) => view.create_pane(&pages::ChannelDraft::default(), None),
        (false, Some(channel)) => view.edit_pane(channel, &selected_automation, None, None, 0),
        (false, None) => {
            pages::channel_settings_empty_pane(NO_SELECTION, pages::FragmentSwap::Inline)
        }
    };

    let list = view.list(&desks, selected.map(|channel| channel.id));
    Ok(Html(pages::channel_settings_page(
        &pages::ChannelSettingsPage {
            user: &workspace_user,
            companies: &companies,
            list: &list,
            pane_html: &pane_html,
        },
    )))
}

/// GET /ui/channels/new - The create-channel form for the pane (Protected).
#[instrument(skip_all)]
async fn create_pane(
    workspace: Workspace,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let company = workspace.scoped_company(query.company_id).await?;
    let view = workspace.view(&company).await?;

    Ok(Html(
        view.create_pane(&pages::ChannelDraft::default(), None),
    ))
}

/// GET /ui/channels/close - Dismiss whichever form the pane holds (Protected).
///
/// What Cancel does: the pane goes back to its placeholder and the sidebar loses its highlight,
/// so cancelling a create and cancelling an edit both leave the workspace in the same state as
/// arriving at `/ui/channels` with nothing selected.
#[instrument(skip_all)]
async fn close_pane(
    workspace: Workspace,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Response> {
    let company = workspace.scoped_company(query.company_id).await?;
    workspace.view(&company).await?.cleared_response().await
}

/// GET /ui/channels/{channel_id} - One channel's settings for the pane (Protected).
#[instrument(skip_all)]
async fn edit_pane(
    workspace: Workspace,
    Path(channel_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Html<String>> {
    let company = workspace.scoped_company(query.company_id).await?;
    let view = workspace.view(&company).await?;
    let channel = view.channel(channel_id).await?;
    let automation = view.automation(channel.id).await?;

    Ok(Html(view.edit_pane(&channel, &automation, None, None, 0)))
}

/// POST /ui/channels - Create a channel from the pane's Simple or Advanced form (Protected).
#[instrument(skip_all)]
async fn create_channel(
    workspace: Workspace,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<ChannelForm>,
) -> AppResult<Response> {
    let company = workspace.scoped_company(query.company_id).await?;
    let view = workspace.view(&company).await?;
    let submitted = SubmittedChannel::new(form);

    let rejected = |message: String| {
        Ok(Html(view.create_pane(&submitted.draft(), Some(&message))).into_response())
    };

    let created = match submitted.write() {
        Ok(write) => {
            workspace
                .channel_use_cases
                .create_channel(
                    workspace.user_id,
                    company.id,
                    write,
                    submitted.form.confirm_spam_disabled(),
                )
                .await
        }
        Err(error) => Err(error),
    };

    match created {
        Ok(channel) => view.saved_response(&channel, 0).await,
        Err(err) => rejected(format!("Failed to create desk: {err}")),
    }
}

/// PUT /ui/channels/{channel_id} - Save one channel's settings (Protected).
#[instrument(skip_all)]
async fn update_channel(
    workspace: Workspace,
    Path(channel_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
    Form(form): Form<ChannelForm>,
) -> AppResult<Response> {
    let company = workspace.scoped_company(query.company_id).await?;
    let view = workspace.view(&company).await?;
    let stored = view.channel(channel_id).await?;
    let automation = view.automation(channel_id).await?;
    let submitted = SubmittedChannel::new(form);

    let rejected = |message: String| {
        Ok(Html(view.edit_pane(
            &stored,
            &automation,
            Some(&submitted.draft()),
            Some(&message),
            0,
        ))
        .into_response())
    };

    let saved = match submitted.write() {
        Ok(write) => {
            workspace
                .channel_use_cases
                .update_channel_with_effects(
                    workspace.user_id,
                    company.id,
                    channel_id,
                    write,
                    submitted.form.confirm_spam_disabled(),
                )
                .await
        }
        Err(error) => Err(error),
    };

    match saved {
        Ok(saved) => {
            view.saved_response(&saved.channel, saved.withheld_layer_attachments)
                .await
        }
        Err(err) => rejected(format!("Failed to save desk: {err}")),
    }
}

/// DELETE /ui/channels/{channel_id} - Delete a channel and clear the pane (Protected).
#[instrument(skip_all)]
async fn delete_channel(
    workspace: Workspace,
    Path(channel_id): Path<Uuid>,
    Query(query): Query<CompanyQuery>,
) -> AppResult<Response> {
    let company = workspace.scoped_company(query.company_id).await?;
    workspace
        .channel_use_cases
        .delete_channel(workspace.user_id, company.id, channel_id)
        .await?;

    workspace.view(&company).await?.cleared_response().await
}

/// Everything the workspace renders from, so each handler names its data once.
struct ChannelSettingsView<'a> {
    channel_use_cases: &'a ChannelUseCases,
    schedule_use_cases: &'a ScheduleUseCases,
    config: &'a AppConfig,
    user_id: Uuid,
    viewer: &'a Viewer,
    company: &'a Company,
    departments: Vec<Department>,
}

/// The desk list: managed desks first, then the ones the viewer may only read (Plan06 U6).
struct DeskRows {
    channels: Vec<Channel>,
    read_only: std::collections::HashSet<Uuid>,
}

impl DeskRows {
    fn managed(&self) -> impl Iterator<Item = &Channel> {
        self.channels
            .iter()
            .filter(|channel| !self.read_only.contains(&channel.id))
    }
}

impl ChannelSettingsView<'_> {
    async fn channels(&self) -> AppResult<DeskRows> {
        // Desks only: rooms are configured under /ui/rooms (09R-P05-D1 D1.1).
        let rows: Vec<_> = self
            .channel_use_cases
            .list_workspace_channels(self.viewer, self.company.id)
            .await?
            .into_iter()
            .filter(|row| !row.channel.is_room())
            .collect();
        let read_only = rows
            .iter()
            .filter(|row| !row.managed)
            .map(|row| row.channel.id)
            .collect();
        Ok(DeskRows {
            channels: rows.into_iter().map(|row| row.channel).collect(),
            read_only,
        })
    }

    /// A channel's automation as its pane needs it, loaded in one step because the schedules card
    /// renders both halves: the schedules themselves, and the bindings they may name.
    async fn automation(&self, channel_id: Uuid) -> AppResult<ChannelAutomation> {
        Ok(ChannelAutomation {
            schedules: self
                .schedule_use_cases
                .list_channel_schedules(self.user_id, self.company.id, channel_id)
                .await?,
            bindings: self
                .schedule_use_cases
                .binding_choices(self.user_id, self.company.id, Some(channel_id))
                .await?,
        })
    }

    /// One desk of the workspace. A room is refused with a pointer to its own settings: this
    /// workspace's forms are desk forms.
    async fn channel(&self, channel_id: Uuid) -> AppResult<Channel> {
        let channel = self
            .channel_use_cases
            .get_company_channel(self.user_id, self.company.id, channel_id)
            .await?
            .ok_or_else(|| AppError::NotFound("Desk not found".into()))?;
        super::channel::desk_only(&channel)?;
        Ok(channel)
    }

    fn list<'c>(
        &'c self,
        desks: &'c DeskRows,
        selected_channel_id: Option<Uuid>,
    ) -> pages::ChannelSettingsList<'c> {
        pages::ChannelSettingsList {
            company: self.company,
            app_domain_name: &self.config.app_domain_name,
            channels: &desks.channels,
            read_only: &desks.read_only,
            departments: &self.departments,
            selected_channel_id,
        }
    }

    fn create_pane(&self, draft: &pages::ChannelDraft<'_>, error: Option<&str>) -> String {
        pages::channel_create_pane(&pages::ChannelCreatePane {
            company: self.company,
            app_domain_name: &self.config.app_domain_name,
            spam_scan_enabled: self.config.is_spam_scan_enabled(),
            draft,
            error,
            departments: &self.departments,
        })
    }

    fn edit_pane(
        &self,
        channel: &Channel,
        automation: &ChannelAutomation,
        draft: Option<&pages::ChannelDraft<'_>>,
        error: Option<&str>,
        withheld_layer_attachments: i64,
    ) -> String {
        pages::channel_edit_pane(&pages::ChannelEditPane {
            company: self.company,
            app_domain_name: &self.config.app_domain_name,
            channel,
            schedules: &automation.schedules,
            schedule_bindings: &automation.bindings,
            spam_scan_enabled: self.config.is_spam_scan_enabled(),
            draft,
            error,
            withheld_layer_attachments,
            departments: &self.departments,
        })
    }

    /// The empty pane plus a sidebar with nothing selected — what cancelling a form and deleting
    /// a channel both leave behind.
    async fn cleared_response(&self) -> AppResult<Response> {
        let desks = self.channels().await?;
        let pane = pages::channel_settings_empty_pane(NO_SELECTION, pages::FragmentSwap::Inline);
        let list =
            pages::channel_settings_list(&self.list(&desks, None), pages::FragmentSwap::OutOfBand);

        Ok(Html(format!("{pane}{list}")).into_response())
    }

    /// What every successful write returns: the saved channel's pane, with the sidebar list
    /// refreshed beside it so a create, rename or slug change shows up immediately.
    async fn saved_response(
        &self,
        channel: &Channel,
        withheld_layer_attachments: i64,
    ) -> AppResult<Response> {
        let automation = self.automation(channel.id).await?;
        let pane = self.edit_pane(channel, &automation, None, None, withheld_layer_attachments);
        let desks = self.channels().await?;
        let list = pages::channel_settings_list(
            &self.list(&desks, Some(channel.id)),
            pages::FragmentSwap::OutOfBand,
        );

        Ok((
            [(
                "HX-Push-Url",
                format!(
                    "/ui/channels?company_id={}&channel_id={}",
                    self.company.id, channel.id
                ),
            )],
            Html(format!("{pane}{list}")),
        )
            .into_response())
    }
}

/// A submitted channel form, kept whole so a rejected save can be re-rendered with what was typed.
///
/// It also owns the one derivation every write needs -- the slug the name falls back to -- so it
/// is not re-derived at a call site.
struct SubmittedChannel {
    form: ChannelForm,
    slug: String,
    participant_emails: String,
}

impl SubmittedChannel {
    fn new(form: ChannelForm) -> Self {
        let slug = form
            .slug
            .as_deref()
            .map(str::trim)
            .filter(|slug| !slug.is_empty())
            .map(String::from)
            .unwrap_or_else(|| slugify(&form.name));

        let participant_emails = form.emails().unwrap_or_default().join(", ");
        Self {
            form,
            slug,
            participant_emails,
        }
    }

    fn draft(&self) -> pages::ChannelDraft<'_> {
        pages::ChannelDraft {
            name: &self.form.name,
            description: self.form.description.as_deref().unwrap_or(""),
            slug: &self.slug,
            alias_slugs: self.form.alias_slugs.as_deref().unwrap_or(""),
            participant_emails: &self.participant_emails,
            enabled: self.form.enabled(),
            add_3rd_party: self.form.add_3rd_party(),
            department_id: self.department().ok().flatten().map(DepartmentId::as_uuid),
        }
    }

    fn department(&self) -> AppResult<Option<DepartmentId>> {
        self.form.department()
    }

    /// The write this submission asks for, against the stored desk when there is one.
    fn write(&self) -> AppResult<ChannelWrite> {
        Ok(ChannelWrite {
            name: self.form.name.clone(),
            description: parse_text_form(self.form.description.clone()),
            slug: self.slug.clone(),
            alias_slugs: parse_list_form(self.form.alias_slugs.clone()),
            participant_emails: self.form.emails(),
            enabled: self.form.enabled(),
            add_3rd_party: self.form.add_3rd_party(),
            created_by: None,
            department_id: self.department()?,
        })
    }
}

#[cfg(test)]
#[path = "ui_channels_tests.rs"]
mod tests;
