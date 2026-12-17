//! `/ui/operator/companies`: what each company is running and how much it may hold at once.
//! Operators only; `OperatorCompanyUseCases` checks every read and write.

use std::sync::Arc;

use axum::{
    Form, Router,
    extract::{FromRef, Path, Query, State},
    http::{HeaderValue, StatusCode, header::CACHE_CONTROL},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;
use uuid::Uuid;

use super::ui::{load_account, workspace_user};
use crate::{
    adapters::http::pages,
    app_error::{AppError, AppResult},
    application::workflow::{
        capacity::{CompanyLimits, WorkflowCapacityPolicy},
        work_limits::{OwnWorkLimits, WorkLimits},
    },
    entities::{
        user::{Caller, User},
        value_objects::EmailAddress,
    },
    infra::config::AppConfig,
    use_cases::{
        operator_companies::{CompanySearch, OperatorCompanyUseCases},
        user::UserUseCases,
    },
};

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Arc<OperatorCompanyUseCases>: FromRef<S>,
    Arc<UserUseCases>: FromRef<S>,
    Arc<AppConfig>: FromRef<S>,
{
    Router::new()
        .route("/ui/operator/companies", get(companies))
        .route("/ui/operator/companies/live", get(companies_live))
        .route("/ui/operator/companies/limits", post(save_limits))
        .route("/ui/operator/companies/{company_id}", get(company))
        .route(
            "/ui/operator/companies/{company_id}/live",
            get(company_live),
        )
        .route(
            "/ui/operator/companies/{company_id}/limits",
            post(save_company_limits),
        )
}

type Companies = State<Arc<OperatorCompanyUseCases>>;
type Users = State<Arc<UserUseCases>>;
type Config = State<Arc<AppConfig>>;

#[derive(Debug, Deserialize)]
struct CompaniesQuery {
    q: Option<String>,
    page: Option<i64>,
}

impl CompaniesQuery {
    fn search(&self) -> AppResult<CompanySearch> {
        CompanySearch::new(self.q.as_deref(), self.page)
    }
}

/// Numbers arrive as text so that a bad one comes back in the form with a reason.
#[derive(Debug, Deserialize)]
struct LimitsForm {
    total: String,
    per_company: String,
    #[serde(flatten)]
    work: WorkLimits<String>,
    expected_revision: i64,
}

/// A blank limit follows the default.
#[derive(Debug, Deserialize)]
struct CompanyLimitsForm {
    jobs: String,
    #[serde(flatten)]
    work: WorkLimits<String>,
    expected_revision: i64,
}

fn limit(text: &str) -> AppResult<u16> {
    text.trim()
        .parse()
        .map_err(|_| AppError::BadRequest("A limit is a whole number".into()))
}

fn own_limit(text: &str) -> AppResult<Option<u16>> {
    (!text.trim().is_empty()).then(|| limit(text)).transpose()
}

/// Every figure is a moment's reading of every company's work; none of it may be cached.
fn no_store(response: impl IntoResponse) -> Response {
    let mut response = response.into_response();
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    response
}

/// A refusal the form can show; anything else is an error page.
fn refusal(error: AppError) -> AppResult<(StatusCode, String)> {
    match error {
        AppError::BadRequest(message) => Ok((StatusCode::UNPROCESSABLE_ENTITY, message)),
        AppError::Conflict(message) => Ok((StatusCode::CONFLICT, message)),
        error => Err(error),
    }
}

async fn companies(
    State(operator): Companies,
    State(users): Users,
    State(config): Config,
    caller: Caller,
    Query(query): Query<CompaniesQuery>,
) -> AppResult<Response> {
    operator.authorize(&caller)?;
    let search = query.search()?;
    let overview = operator.overview(&caller, &search).await?;
    let account = load_account(&users, caller.user_id).await?;
    Ok(no_store(with_user(&account, &config, |user| {
        pages::operator_companies_page(user, &overview, &search, None)
    })))
}

async fn companies_live(
    State(operator): Companies,
    caller: Caller,
    Query(query): Query<CompaniesQuery>,
) -> AppResult<Response> {
    operator.authorize(&caller)?;
    let search = query.search()?;
    let overview = operator.overview(&caller, &search).await?;
    Ok(no_store(Html(pages::operator_companies_live(
        &overview, &search,
    ))))
}

async fn save_limits(
    State(operator): Companies,
    State(users): Users,
    State(config): Config,
    caller: Caller,
    Form(form): Form<LimitsForm>,
) -> AppResult<Response> {
    operator.authorize(&caller)?;
    let saved = match parse_limits(&form) {
        Ok((policy, work)) => {
            operator
                .set_limits(&caller, policy, work, form.expected_revision)
                .await
        }
        Err(error) => Err(error),
    };
    let Err(error) = saved else {
        return Ok(Redirect::to(pages::OPERATOR_COMPANIES_PATH).into_response());
    };
    let (status, message) = refusal(error)?;
    let search = CompanySearch::default();
    let overview = operator.overview(&caller, &search).await?;
    let account = load_account(&users, caller.user_id).await?;
    let refused = pages::RefusedLimits {
        // After a conflict the form shows what the other operator saved, under its revision.
        typed: (status != StatusCode::CONFLICT).then_some(pages::TypedLimits {
            total: form.total,
            per_company: form.per_company,
            work: form.work,
        }),
        error: message,
    };
    let page = with_user(&account, &config, |user| {
        pages::operator_companies_page(user, &overview, &search, Some(&refused))
    });
    Ok(no_store((status, page)))
}

fn parse_limits(form: &LimitsForm) -> AppResult<(WorkflowCapacityPolicy, WorkLimits)> {
    Ok((
        WorkflowCapacityPolicy::new(limit(&form.total)?, limit(&form.per_company)?)?,
        WorkLimits::try_from_fn(|kind| limit(form.work.get(kind)))?,
    ))
}

async fn company(
    State(operator): Companies,
    State(users): Users,
    State(config): Config,
    caller: Caller,
    Path(company): Path<Uuid>,
) -> AppResult<Response> {
    let work = operator.company_work(&caller, company).await?;
    let activity = operator.company_activity(&caller, company).await?;
    let account = load_account(&users, caller.user_id).await?;
    Ok(no_store(with_user(&account, &config, |user| {
        pages::operator_company_page(user, &work, &activity, None)
    })))
}

async fn company_live(
    State(operator): Companies,
    caller: Caller,
    Path(company): Path<Uuid>,
) -> AppResult<Response> {
    let work = operator.company_work(&caller, company).await?;
    Ok(no_store(Html(pages::operator_company_live(&work))))
}

async fn save_company_limits(
    State(operator): Companies,
    State(users): Users,
    State(config): Config,
    caller: Caller,
    Path(company): Path<Uuid>,
    Form(form): Form<CompanyLimitsForm>,
) -> AppResult<Response> {
    operator.authorize(&caller)?;
    let saved = match parse_company_limits(&form) {
        Ok(limits) => {
            operator
                .set_company_limits(&caller, company, limits, form.expected_revision)
                .await
        }
        Err(error) => Err(error),
    };
    let Err(error) = saved else {
        return Ok(Redirect::to(&pages::operator_company_path(company)).into_response());
    };
    let (status, message) = refusal(error)?;
    let work = operator.company_work(&caller, company).await?;
    let activity = operator.company_activity(&caller, company).await?;
    let account = load_account(&users, caller.user_id).await?;
    let refused = pages::RefusedCompanyLimits {
        typed: (status != StatusCode::CONFLICT).then_some(pages::TypedCompanyLimits {
            jobs: form.jobs,
            work: form.work,
        }),
        error: message,
    };
    let page = with_user(&account, &config, |user| {
        pages::operator_company_page(user, &work, &activity, Some(&refused))
    });
    Ok(no_store((status, page)))
}

fn parse_company_limits(form: &CompanyLimitsForm) -> AppResult<CompanyLimits> {
    Ok(CompanyLimits {
        jobs: own_limit(&form.jobs)?,
        work: OwnWorkLimits::try_from_fn(|kind| own_limit(form.work.get(kind)))?,
    })
}

fn with_user(
    account: &User,
    config: &AppConfig,
    page: impl FnOnce(&pages::MailboxUser<'_>) -> String,
) -> Html<String> {
    let email = EmailAddress::from(account.email.as_str());
    Html(page(&workspace_user(account, &email, config)))
}

#[cfg(test)]
#[path = "ui_operator_tests.rs"]
mod tests;
