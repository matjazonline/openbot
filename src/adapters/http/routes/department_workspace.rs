//! `/ui/departments`: the Departments workspace (ui-department 02). Every read goes through
//! `DepartmentWorkspace`, which derives what the reader may see from current state.
use crate::{
    adapters::http::{
        app_state::AppState,
        auth::{AuthError, AuthenticatedUser},
        pages,
    },
    app_error::{AppError, AppResult},
    application::department_workspace::*,
    entities::{
        department::DepartmentId,
        user::{User, Viewer},
        value_objects::EmailAddress,
    },
    infra::config::AppConfig,
    use_cases::company::CompanyUseCases,
};
use axum::{
    Router,
    extract::{FromRequestParts, Path, Query},
    http::{header, request::Parts},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use std::sync::Arc;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/ui/departments", get(workspace_page))
        .route(
            "/ui/departments/building/events",
            get(super::building_events::building_events_stream),
        )
        .route("/ui/departments/{department}", get(department_page))
}

/// The workspace's URL. Unknown parameters and values are refused, not ignored.
#[derive(Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkspaceQuery {
    pub company_id: Option<Uuid>,
    pub department_id: Option<Uuid>,
    pub branch: Option<Uuid>,
    pub view: Option<String>,
    pub window: Option<String>,
    pub sort: Option<String>,
    pub tab: Option<String>,
    /// The detail page's Work filter.
    pub filter: Option<String>,
    pub q: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
    pub part: Option<String>,
    pub floor: Option<usize>,
}

impl WorkspaceQuery {
    pub fn request(&self) -> AppResult<WorkspaceRequest> {
        if self.filter.is_some() {
            return Err(AppError::BadRequest(
                "Filters belong to a department's Work tab.".into(),
            ));
        }
        let view = DepartmentView::parse(self.view.as_deref().unwrap_or("map"))?;
        let request = self.parse("work", pages::department_workspace::default_limit(view))?;
        if !matches!(
            request.tab,
            DepartmentTab::Work | DepartmentTab::Members | DepartmentTab::Desks
        ) {
            return Err(AppError::BadRequest("Unknown inspector tab.".into()));
        }
        Ok(request)
    }

    /// A department's page: the workspace state it came from, its tab, filter and page. A
    /// `department_id` other than the page's own is refused.
    pub fn detail_request(&self, id: DepartmentId) -> AppResult<WorkspaceRequest> {
        if self
            .department_id
            .is_some_and(|selected| selected != id.as_uuid())
        {
            return Err(crate::use_cases::department::department_not_found());
        }
        let mut request = self.parse("overview", PageInput::DEFAULT_LIMIT)?;
        request.filter = WorkFilter::parse(self.filter.as_deref().unwrap_or("open"))?;
        if request.filter != WorkFilter::Open && request.tab != DepartmentTab::Work {
            return Err(AppError::BadRequest(
                "Filters belong to the Work tab.".into(),
            ));
        }
        request.selected = Some(id);
        Ok(request)
    }

    fn parse(&self, default_tab: &str, default_limit: usize) -> AppResult<WorkspaceRequest> {
        if self.part.as_deref().is_some_and(|part| part != "workspace") {
            return Err(AppError::BadRequest("Unknown department fragment.".into()));
        }
        let view = DepartmentView::parse(self.view.as_deref().unwrap_or("map"))?;
        if self.floor.is_some() && view != DepartmentView::Building {
            return Err(AppError::BadRequest(
                "Floor selection belongs to the Building view.".into(),
            ));
        }
        if self
            .q
            .as_deref()
            .is_some_and(|q| q.chars().count() > MAX_SEARCH_CHARS)
        {
            return Err(AppError::BadRequest(format!(
                "Department search is limited to {MAX_SEARCH_CHARS} characters."
            )));
        }
        Ok(WorkspaceRequest {
            view,
            tab: DepartmentTab::parse(self.tab.as_deref().unwrap_or(default_tab))?,
            window: CompletionWindow::parse(self.window.as_deref().unwrap_or("today"))?,
            sort: DepartmentSort::parse(self.sort.as_deref().unwrap_or("default"))?,
            q: self.q.clone().unwrap_or_default(),
            selected: self.department_id.map(DepartmentId::new),
            branch: self.branch.map(DepartmentId::new),
            floor: self.floor,
            page: PageInput::new(self.cursor.as_deref(), self.limit.unwrap_or(default_limit))?,
            ..WorkspaceRequest::default()
        })
    }
}

pub(super) struct Browser {
    pub account: User,
    pub workspace: Arc<DepartmentWorkspace>,
    pub companies: Arc<CompanyUseCases>,
    pub learning: Option<Arc<crate::application::learning::LearningUseCases>>,
    pub config: Arc<AppConfig>,
}

impl FromRequestParts<AppState> for Browser {
    type Rejection = AuthError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let auth = AuthenticatedUser::from_request_parts(parts, state).await?;
        let account = state
            .user_use_cases
            .get_user_by_id(auth.id)
            .await
            .map_err(|_| AuthError::ServiceUnavailable)?
            .ok_or(AuthError::RedirectToLogin)?;
        Ok(Self {
            account,
            workspace: state.department_workspace.clone(),
            companies: state.company_use_cases.clone(),
            learning: Some(state.learning_use_cases.clone()),
            config: state.config.clone(),
        })
    }
}

impl Browser {
    fn viewer(&self) -> Viewer {
        Viewer {
            user_id: self.account.id,
            email: EmailAddress::from(self.account.email.as_str()),
            email_verified_at: self.account.email_verified_at,
        }
    }
}

fn resolve_workspace_selection(
    request: &mut WorkspaceRequest,
    explicit_department: bool,
    listing: &WorkspaceListing,
    building: Option<&BuildingProjection>,
) {
    if let Some(projection) = building {
        request.floor = Some(projection.floor.index);
        if !explicit_department {
            request.selected = projection
                .floor
                .units
                .iter()
                .find(|unit| !unit.archived)
                .or_else(|| projection.floor.units.first())
                .map(|unit| unit.id)
                .or_else(|| listing.selected.as_ref().map(|card| card.department.id));
        }
    } else {
        request.selected = listing.selected.as_ref().map(|card| card.department.id);
    }
}

/// The map or the directory with the shared inspector. With no company in the URL, the reader's
/// first team company; a company they are not on the team of is not found, as the rail hides it.
pub(super) async fn workspace_page(
    browser: Browser,
    Query(query): Query<WorkspaceQuery>,
) -> AppResult<Response> {
    let mut request = query.request()?;
    let companies: Vec<_> = browser
        .companies
        .list_accessible_companies(browser.account.id)
        .await?
        .into_iter()
        .filter(|access| access.membership.is_team())
        .collect();
    let viewer = browser.viewer();
    let user = super::ui::workspace_user(&browser.account, &viewer.email, &browser.config);
    let Some(company) = query
        .company_id
        .or_else(|| companies.first().map(|access| access.company.id))
    else {
        return Ok(private(
            Html(pages::mailbox_no_company_page(&user)).into_response(),
        ));
    };
    let Some(access) = companies.iter().find(|access| access.company.id == company) else {
        return Err(AppError::NotFound("Company not found".into()));
    };
    let scope = browser
        .workspace
        .scope(&viewer, company, request.window)
        .await?;
    let building = match request.view {
        DepartmentView::Building => Some(
            browser
                .workspace
                .building(&scope, request.floor, request.selected)
                .await?,
        ),
        DepartmentView::Map | DepartmentView::Directory => None,
    };
    let mut listing_request = request.clone();
    if request.view == DepartmentView::Building
        && request
            .selected
            .is_some_and(|id| scope.department(id).is_err())
    {
        listing_request.selected = None;
    }
    let listing = browser.workspace.listing(&scope, &listing_request).await?;
    resolve_workspace_selection(
        &mut request,
        query.department_id.is_some(),
        &listing,
        building.as_ref(),
    );
    let snapshot = match request.selected {
        Some(department) if request.view == DepartmentView::Building => Some(
            browser
                .workspace
                .building_snapshot(&scope, department)
                .await?,
        ),
        Some(department) => Some(browser.workspace.snapshot(&scope, department).await?),
        None => None,
    };
    let location = pages::department_workspace::Location { company, request };
    let content =
        pages::department_workspace::workspace(&pages::department_workspace::WorkspaceView {
            scope: &scope,
            listing: &listing,
            snapshot: snapshot.as_ref(),
            building: building.as_ref(),
            location: &location,
            companies: &companies,
            domain: &browser.config.app_domain_name,
        });
    if query.part.is_some() {
        return Ok(private(Html(content).into_response()));
    }
    let user = user.with_company_membership(access.membership);
    Ok(private(
        Html(pages::ui_shell(&pages::UiShell {
            title: "Departments",
            user: &user,
            company: Some(&access.company),
            section: pages::UiSection::Departments,
            content: &content,
        }))
        .into_response(),
    ))
}

/// A department's full page (ui-department 03), in the same company scope as the workspace: a
/// department the reader may not see is not found.
pub(super) async fn department_page(
    browser: Browser,
    Path(id): Path<Uuid>,
    Query(query): Query<WorkspaceQuery>,
) -> AppResult<Response> {
    let id = DepartmentId::new(id);
    let request = query.detail_request(id)?;
    let company = query
        .company_id
        .ok_or_else(|| AppError::BadRequest("Choose a company.".into()))?;
    let companies = browser
        .companies
        .list_accessible_companies(browser.account.id)
        .await?;
    let Some(access) = companies
        .iter()
        .find(|access| access.company.id == company && access.membership.is_team())
    else {
        return Err(AppError::NotFound("Company not found".into()));
    };
    let viewer = browser.viewer();
    let scope = browser
        .workspace
        .scope(&viewer, company, request.window)
        .await?;
    if let Some(branch) = request.branch {
        scope.department(branch)?;
    }
    let detail = browser.workspace.detail(&scope, id, &request).await?;
    let learning = if request.tab == DepartmentTab::Learning {
        let Some(uc) = &browser.learning else {
            return Err(AppError::NotFound("Department not found".into()));
        };
        Some(
            uc.department_overview(
                browser.account.id,
                crate::domain::workflow::CompanyId::new(company),
                id,
            )
            .await?,
        )
    } else {
        None
    };
    let location = pages::department_workspace::Location { company, request };
    let content =
        pages::department_workspace::department_detail(&pages::department_workspace::DetailView {
            scope: &scope,
            detail: &detail,
            learning: learning.as_ref(),
            location: &location,
            domain: &browser.config.app_domain_name,
        });
    if query.part.is_some() {
        return Ok(private(Html(content).into_response()));
    }
    let user = super::ui::workspace_user(&browser.account, &viewer.email, &browser.config)
        .with_company_membership(access.membership);
    Ok(private(
        Html(pages::ui_shell(&pages::UiShell {
            title: &detail.card.department.name,
            user: &user,
            company: Some(&access.company),
            section: pages::UiSection::Departments,
            content: &content,
        }))
        .into_response(),
    ))
}

/// Department reads are per viewer and current; nothing may cache them.
pub(super) fn private(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("private, no-store"),
    );
    response
}

/// One GET of a workspace or department URL as the browser's account, through the real `Query`
/// extractor and handler, as status, `Cache-Control` and body. The route tests use it, and so do
/// the persistence tests that seed live work (`department_workspace_live_`).
#[cfg(test)]
async fn serve(browser: Browser, url: &str) -> (axum::http::StatusCode, Option<String>, String) {
    let uri: axum::http::Uri = url.parse().unwrap();
    let response = match Query::<WorkspaceQuery>::try_from_uri(&uri) {
        Err(rejection) => rejection.into_response(),
        Ok(query) => match uri.path().strip_prefix("/ui/departments/") {
            Some(id) => department_page(browser, Path(id.parse().unwrap()), query).await,
            None => workspace_page(browser, query).await,
        }
        .unwrap_or_else(IntoResponse::into_response),
    };
    let status = response.status();
    let cache = response
        .headers()
        .get(header::CACHE_CONTROL)
        .map(|value| value.to_str().unwrap().to_owned());
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 22)
        .await
        .unwrap();
    (status, cache, String::from_utf8(bytes.to_vec()).unwrap())
}

/// [`serve`] for tests outside the routes module: `account` reads `url` with the test config.
#[cfg(test)]
pub(crate) async fn serve_for_tests(
    account: User,
    workspace: Arc<DepartmentWorkspace>,
    companies: Arc<CompanyUseCases>,
    url: &str,
) -> (axum::http::StatusCode, String) {
    serve_for_tests_with_learning(account, workspace, companies, None, url).await
}

/// [`serve`] for tests that also exercise the manager-only `tab=learning` panel.
#[cfg(test)]
pub(crate) async fn serve_for_tests_with_learning(
    account: User,
    workspace: Arc<DepartmentWorkspace>,
    companies: Arc<CompanyUseCases>,
    learning: Option<Arc<crate::application::learning::LearningUseCases>>,
    url: &str,
) -> (axum::http::StatusCode, String) {
    let browser = Browser {
        account,
        workspace,
        companies,
        learning,
        config: super::ui::stream_tests::test_config(),
    };
    let (status, _, body) = serve(browser, url).await;
    (status, body)
}

#[cfg(test)]
#[path = "department_workspace_tests.rs"]
mod tests;
