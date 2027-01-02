//! The browser workspaces over the workflow commands (p09): the same lifecycle commands the
//! JSON routes call, rendered as server-side HTML for htmx. A page is scoped to a company the
//! caller owns or administers (`load_managed_company`), and every command authorizes again.
use super::*;
use crate::adapters::http::pages;
use crate::adapters::http::routes::ui::{
    load_account, load_administered_company, load_managed_company, workspace_user,
};
use crate::entities::company::{Company, CompanyAccess};
use crate::entities::value_objects::EmailAddress;
use crate::infra::config::AppConfig;
use crate::use_cases::{agent::AgentUseCases, company::CompanyUseCases, user::UserUseCases};
use axum::{
    extract::FromRequestParts,
    http::{HeaderValue, request::Parts},
    response::Html,
};

mod authoring;
mod memory;
mod runs;
#[cfg(test)]
pub(crate) use runs::fixture_browser_routes;
#[cfg(test)]
pub(crate) use runs::page_for_tests as run_page_for_tests;
#[cfg(test)]
pub(crate) use runs::rerun_for_tests;
#[cfg(test)]
pub(crate) use runs::submit_gmail_selection_for_tests;
mod typesafe;

pub fn router() -> Router<AppState> {
    authoring::router()
        .merge(runs::router())
        .merge(typesafe::router())
        .merge(memory::router())
}

/// What every workspace handler starts from: the engine, the use cases its pages read, and the
/// caller.
#[derive(Clone)]
pub(super) struct Ui {
    engine: Engine,
    companies: Arc<CompanyUseCases>,
    users: Arc<UserUseCases>,
    agents: Arc<AgentUseCases>,
    departments: Arc<crate::use_cases::department::DepartmentUseCases>,
    attention: Arc<crate::application::attention::AttentionUseCases>,
    learning: Option<Arc<crate::application::learning::LearningUseCases>>,
    skills: Option<Arc<crate::use_cases::skill::SkillUseCases>>,
    config: Arc<AppConfig>,
    user: Uuid,
}

impl FromRequestParts<AppState> for Ui {
    type Rejection = crate::adapters::http::auth::AuthError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let user = AuthenticatedUser::from_request_parts(parts, state).await?;
        Ok(Self {
            engine: state.workflow.clone(),
            companies: state.company_use_cases.clone(),
            users: state.user_use_cases.clone(),
            agents: state.agent_use_cases.clone(),
            departments: state.department_use_cases.clone(),
            attention: state.attention_use_cases.clone(),
            learning: Some(state.learning_use_cases.clone()),
            skills: Some(state.skill_use_cases.clone()),
            config: state.config.clone(),
            user: user.id,
        })
    }
}

impl Ui {
    fn actor(&self) -> AppResult<WorkflowActor> {
        WorkflowActor::authenticated(self.user)
    }

    /// A company the caller administers (owner or root admin), for the company-wide run views
    /// and the tool registry; any other id is not found.
    async fn company(&self, company_id: Uuid) -> AppResult<Company> {
        Ok(self
            .companies
            .managed_company(self.user, company_id)
            .await?
            .company)
    }

    /// A company in which the caller manages at least one unit, for authoring and bindings; any
    /// other id is not found. Each definition and binding is then checked on its own.
    async fn unit_company(&self, company_id: Uuid) -> AppResult<Company> {
        Ok(self.unit_access(company_id).await?.company)
    }

    /// [`Self::unit_company`] with what the caller is to it, for controls only owners and admins
    /// are offered. A rendering hint: every write is checked again by its command.
    async fn unit_access(&self, company_id: Uuid) -> AppResult<CompanyAccess> {
        self.companies
            .administered_company(self.user, company_id)
            .await
    }

    /// The whole-page frame for the run views: the caller as the shell shows them, and the
    /// company picked from those they administer (`None` when they administer none).
    async fn frame(&self, requested: Option<Uuid>) -> AppResult<Frame> {
        let account = load_account(&self.users, self.user).await?;
        // Workflow listing pages keep their empty-workspace response for an unavailable
        // scope; detail/command routes use company()'s concealed 404. Outages still propagate.
        let company = match load_managed_company(&self.companies, self.user, requested).await {
            Ok((_, company)) => company,
            Err(AppError::NotFound(_)) => None,
            Err(error) => return Err(error),
        };
        Ok(Frame { account, company })
    }

    /// [`Self::frame`] for the authoring library: companies in which the caller manages a unit.
    async fn unit_frame(&self, requested: Option<Uuid>) -> AppResult<Frame> {
        let account = load_account(&self.users, self.user).await?;
        let company = match load_administered_company(&self.companies, self.user, requested).await {
            Ok((_, company)) => company,
            Err(AppError::NotFound(_)) => None,
            Err(error) => return Err(error),
        };
        Ok(Frame { account, company })
    }
}

pub(super) struct Frame {
    account: crate::entities::user::User,
    company: Option<CompanyAccess>,
}

impl Frame {
    /// The shell's user, with the membership the managed company implies.
    fn render(
        &self,
        config: &AppConfig,
        page: impl FnOnce(&pages::MailboxUser<'_>, &Company) -> String,
    ) -> String {
        let email = EmailAddress::from(self.account.email.as_str());
        let user = workspace_user(&self.account, &email, config);
        match &self.company {
            None => pages::mailbox_no_company_page(&user),
            Some(access) => {
                let user = user.with_company_access(access);
                page(&user, &access.company)
            }
        }
    }

    /// The account as a viewer, for reads that take one.
    fn viewer(&self) -> crate::entities::user::Viewer {
        crate::entities::user::Viewer {
            user_id: self.account.id,
            email: EmailAddress::from(self.account.email.as_str()),
            email_verified_at: self.account.email_verified_at,
        }
    }
}

/// The department and attention use cases a test `Ui` reads through.
#[cfg(test)]
pub(super) fn test_reads(
    persistence: &crate::adapters::persistence::PostgresPersistence,
) -> (
    Arc<crate::use_cases::department::DepartmentUseCases>,
    Arc<crate::application::attention::AttentionUseCases>,
) {
    let shared = Arc::new(persistence.clone());
    (
        Arc::new(crate::use_cases::department::DepartmentUseCases::new(
            shared.clone(),
            Arc::new(
                crate::adapters::persistence::department::PostgresDepartments::new(
                    persistence.clone(),
                    crate::adapters::persistence::test_support::provisioning_templates(),
                ),
            ),
        )),
        Arc::new(crate::application::attention::AttentionUseCases::new(
            shared.clone(),
            shared.clone(),
            shared.clone(),
            shared,
            Arc::new(crate::adapters::monitoring::InMemoryMonitor::new()),
        )),
    )
}

/// A urlencoded form as its fields in order, repeated and dynamic names included (the
/// publication selections are `mcp:<slot>:<tool>` and `http:<tool>` fields).
pub(super) struct FormFields(Vec<(String, String)>);

impl FormFields {
    pub(super) fn parse(body: &[u8]) -> Self {
        Self(url::form_urlencoded::parse(body).into_owned().collect())
    }
    pub(super) fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
    pub(super) fn text(&self, name: &str) -> String {
        self.get(name).unwrap_or_default().to_owned()
    }
    pub(super) fn number(&self, name: &str) -> AppResult<u64> {
        self.get(name)
            .and_then(|value| value.trim().parse().ok())
            .ok_or_else(|| AppError::BadRequest(format!("The form's {name} is missing")))
    }
    pub(super) fn pairs(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }
}

/// An htmx answer that also moves the address bar, so a reload lands on the same view.
pub(super) fn pushed(html: String, url: &str) -> Response {
    let mut response = Html(html).into_response();
    if let Ok(value) = HeaderValue::from_str(url) {
        response.headers_mut().insert("HX-Push-Url", value);
    }
    response
}
