//! Company-scoped workflow routes (p08 B3b-1): JSON over the owning application commands for
//! definitions, templates, bindings, runs, decisions and workflow tools, and the decision page
//! the review notices link to. The commands authorize; a read authorizes the company and the
//! record's own association before showing it. Writes that create work take a client key;
//! edits take the revision the caller saw.
use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, FromRef},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post, put},
};
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    adapters::http::{app_state::AppState, auth::AuthenticatedUser},
    app_error::{AppError, AppResult},
    application::workflow::{
        RelatedAssociation, WorkflowActor, WorkflowOperation, compiler::Diagnostic,
        lifecycle::LifecycleError,
    },
    domain::workflow::CompanyId,
    infra::workflow::WorkflowServices,
};

mod bindings;
mod board;
mod channel_replies;
mod company_templates;
mod decisions;
mod definitions;
mod escalations;
mod history;
mod jev;
mod reconciliations;
mod tools;
mod ui;
#[cfg(test)]
pub(crate) use ui::fixture_browser_routes;
#[cfg(test)]
pub(crate) use ui::rerun_for_tests;
#[cfg(test)]
pub(crate) use ui::run_page_for_tests;
#[cfg(test)]
pub(crate) use ui::submit_gmail_selection_for_tests;

/// A save carries a source of up to `MAX_SOURCE_BYTES` (256 KiB) as a JSON string, which escaping
/// can grow up to six-fold; nothing else here comes close.
const BODY_LIMIT: usize = 2 * 1024 * 1024;

pub fn router() -> Router<AppState> {
    let company = "/api/companies/{company_id}";
    Router::new()
        .merge(selection_routes())
        .route(
            &format!("{company}/workflow-templates"),
            get(definitions::templates),
        )
        .route(
            &format!("{company}/workflow-templates/{{template_id}}/copy"),
            post(definitions::copy_template),
        )
        .route(
            &format!("{company}/company-workflow-templates"),
            get(company_templates::list).post(company_templates::create),
        )
        .route(
            &format!("{company}/company-workflow-templates/{{template_id}}"),
            get(company_templates::read)
                .put(company_templates::update)
                .delete(company_templates::delete),
        )
        .route(
            &format!("{company}/company-workflow-templates/{{template_id}}/copy"),
            post(company_templates::copy),
        )
        .route(&format!("{company}/workflow-bindings"), get(bindings::list))
        .route(
            &format!("{company}/meta-financial-enrollments"),
            post(bindings::claim_meta_financial_enrollment),
        )
        .route(
            &format!("{company}/channels/{{channel_id}}/response"),
            get(channel_replies::read).put(channel_replies::configure),
        )
        .merge(run_routes())
        .route(
            &format!("{company}/workflow-decisions/{{decision_id}}/comments"),
            post(decisions::comment),
        )
        .route("/ui/workflow-decisions/{decision_id}", get(decisions::page))
        .route(
            &format!("{company}/workflow-escalations/{{decision_id}}"),
            get(escalations::read),
        )
        .route(
            &format!("{company}/workflow-escalations/{{decision_id}}/submit"),
            post(escalations::submit),
        )
        .route(
            "/ui/workflow-decisions/escalations/{decision_id}",
            get(escalations::page),
        )
        .route(
            "/ui/workflow-decisions/escalations/{decision_id}/submit",
            post(escalations::ui_submit),
        )
        .route(
            "/ui/workflow-decisions/{decision_id}/submit",
            post(decisions::ui_submit),
        )
        .route(
            "/ui/workflow-decisions/{decision_id}/comments",
            post(decisions::ui_comment),
        )
        .route(&format!("{company}/workflow-tools"), get(tools::list))
        .route(
            &format!("{company}/workflow-tools/{{name}}"),
            put(tools::register).delete(tools::revoke),
        )
        .merge(jev::router())
        .merge(ui::router())
        .layer(axum::middleware::map_response(private_workflow_response))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
}

async fn private_workflow_response(mut response: Response) -> Response {
    response.headers_mut().insert(
        axum::http::header::CACHE_CONTROL,
        axum::http::HeaderValue::from_static("private, no-store"),
    );
    response
}

pub(super) fn selection_routes<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Engine: FromRef<S>,
{
    let company = "/api/companies/{company_id}";
    Router::new()
        .route(
            &format!("{company}/workflow-definitions"),
            get(definitions::list),
        )
        .route(
            &format!("{company}/workflow-definitions/{{workflow_id}}"),
            get(definitions::read).put(definitions::save),
        )
        .route(
            &format!("{company}/workflow-definitions/{{workflow_id}}/validate"),
            post(definitions::validate),
        )
        .route(
            &format!("{company}/workflow-definitions/{{workflow_id}}/publish"),
            post(definitions::publish),
        )
        .route(
            &format!("{company}/workflow-definitions/{{workflow_id}}/archive"),
            post(definitions::archive),
        )
        .route(
            &format!("{company}/workflow-bindings/{{binding_id}}"),
            get(bindings::read).put(bindings::configure),
        )
        .route(
            &format!("{company}/workflow-bindings/{{binding_id}}/meeting-completed"),
            get(bindings::read_meeting_trigger).put(bindings::set_meeting_trigger),
        )
        .route(
            &format!("{company}/workflow-bindings/{{binding_id}}/activate"),
            post(bindings::activate),
        )
        .route(
            &format!("{company}/workflow-bindings/{{binding_id}}/deactivate"),
            post(bindings::deactivate),
        )
        .route(
            &format!("{company}/workflow-bindings/{{binding_id}}/runs"),
            post(bindings::start_run),
        )
        .route(
            &format!("{company}/workflow-runs/{{run_id}}/meta-review-rerun"),
            post(bindings::retry_meta_review),
        )
        .route(
            &format!("{company}/workflow-decisions/{{decision_id}}"),
            get(decisions::read),
        )
        .route(
            &format!("{company}/workflow-decisions/{{decision_id}}/submit"),
            post(decisions::submit),
        )
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
}

/// The run routes, over any state that holds the engine, so a test can mount them by themselves:
/// the static `board` segment answers before `{run_id}` would refuse it as an id.
pub(super) fn run_routes<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    Engine: FromRef<S>,
{
    let runs = "/api/companies/{company_id}/workflow-runs";
    Router::new()
        .route(runs, get(bindings::runs))
        .route(&format!("{runs}/board"), get(board::board))
        .route(&format!("{runs}/{{run_id}}"), get(bindings::run))
        .route(
            &format!("{runs}/{{run_id}}/steps/{{execution_id}}/history"),
            get(history::read),
        )
        .route(&format!("{runs}/{{run_id}}/cancel"), post(bindings::cancel))
        .route(&format!("{runs}/{{run_id}}/retry"), post(bindings::retry))
        .route(
            &format!("{runs}/{{run_id}}/reconciliations"),
            post(reconciliations::reconcile),
        )
}

/// A route's failure: an application error as the app maps it, or a compiler diagnostic as a
/// 422 the editor can point at.
#[derive(Debug)]
pub enum WorkflowError {
    App(AppError),
    Diagnostic(Box<Diagnostic>),
}
impl From<AppError> for WorkflowError {
    fn from(error: AppError) -> Self {
        Self::App(error)
    }
}
impl From<LifecycleError> for WorkflowError {
    fn from(error: LifecycleError) -> Self {
        match error {
            LifecycleError::Application(error) => Self::App(error),
            LifecycleError::Validation(diagnostic) => Self::Diagnostic(diagnostic),
        }
    }
}
impl From<crate::application::workflow::templates::TemplateError> for WorkflowError {
    fn from(error: crate::application::workflow::templates::TemplateError) -> Self {
        use crate::application::workflow::templates::TemplateError;
        match error {
            TemplateError::Application(error) => Self::App(error),
            TemplateError::Validation(diagnostic) => Self::Diagnostic(diagnostic),
            TemplateError::Missing | TemplateError::Duplicate(_) => {
                Self::App(AppError::NotFound("Workflow template not found".into()))
            }
            TemplateError::StaleRevision => Self::App(AppError::Conflict(
                "The template revision changed; reload the catalogue".into(),
            )),
            TemplateError::Limit(limit) => {
                Self::App(AppError::BadRequest(format!("Template limit: {limit}")))
            }
        }
    }
}
impl IntoResponse for WorkflowError {
    fn into_response(self) -> Response {
        match self {
            // Lock contention under the reconciliation budget is retryable (P08-D3 F070); the
            // app answers other timeouts with 500. Logged here, because this branch bypasses
            // `AppError::into_response`, which is where every other failed request is.
            Self::App(AppError::Timeout(message)) => {
                tracing::warn!("Workflow request timed out; answered 503");
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    [(axum::http::header::RETRY_AFTER, "1")],
                    message,
                )
                    .into_response()
            }
            Self::App(error) => error.into_response(),
            Self::Diagnostic(diagnostic) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({"diagnostic": {
                    "code": diagnostic.code,
                    "message": diagnostic.message.as_ref(),
                    "field_path": diagnostic.field_path.as_ref(),
                    "line": diagnostic.span.line,
                    "column": diagnostic.span.column,
                    "instance_path": diagnostic.instance_path.as_deref(),
                    "schema_path": diagnostic.schema_path.as_deref(),
                }})),
            )
                .into_response(),
        }
    }
}

pub type WorkflowResult<T> = Result<T, WorkflowError>;

fn actor(user: &AuthenticatedUser) -> AppResult<WorkflowActor> {
    WorkflowActor::authenticated(user.id)
}

fn company(id: Uuid) -> CompanyId {
    CompanyId::new(id)
}

/// Owner/admin of the company who can see `association`; otherwise the record is not found.
async fn authorize(
    engine: &WorkflowServices,
    company: CompanyId,
    actor: WorkflowActor,
    association: RelatedAssociation,
) -> AppResult<()> {
    engine
        .authorization()
        .authorize(company, actor, association, WorkflowOperation::Inspect)
        .await
}

fn association_json(association: RelatedAssociation) -> Value {
    match association {
        RelatedAssociation::Company => json!({"kind": "company"}),
        RelatedAssociation::Channel(channel) => {
            json!({"kind": "channel", "channel_id": channel.as_uuid()})
        }
        RelatedAssociation::Principal(principal) => {
            json!({"kind": "principal", "principal_id": principal.as_uuid()})
        }
        RelatedAssociation::Thread { target, thread_id } => {
            json!({"kind": "thread", "target": target, "thread_id": thread_id.as_uuid()})
        }
    }
}

/// Company, one inbox, or a thread pinned to its exact typed inbox target.
#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum AssociationBody {
    Company,
    Channel {
        channel_id: Uuid,
    },
    Principal {
        principal_id: Uuid,
    },
    Thread {
        target: crate::entities::address::AddressTarget,
        thread_id: Uuid,
    },
}
impl From<AssociationBody> for RelatedAssociation {
    fn from(body: AssociationBody) -> Self {
        use crate::application::workflow::{RelatedChannelId, RelatedThreadId};
        match body {
            AssociationBody::Company => Self::Company,
            AssociationBody::Channel { channel_id } => {
                Self::Channel(RelatedChannelId::new(channel_id))
            }
            AssociationBody::Principal { principal_id } => {
                Self::Principal(crate::entities::transport::PrincipalId::new(principal_id))
            }
            AssociationBody::Thread { target, thread_id } => Self::Thread {
                target,
                thread_id: RelatedThreadId::new(thread_id),
            },
        }
    }
}

fn ok<T: Serialize>(value: T) -> Json<T> {
    Json(value)
}

/// `?after=<id of the last row seen>&limit=<1..=200>`.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListQuery {
    pub after: Option<Uuid>,
    pub limit: Option<i64>,
}
impl ListQuery {
    fn page(&self) -> AppResult<crate::application::workflow::reads::PageRequest> {
        crate::application::workflow::reads::PageRequest::new(self.after, self.limit)
    }
}

/// `{items, next}`: `next` is the cursor for the following page, `null` on the last one. A page
/// may hold fewer items than its size (rows the caller may not see are left out) and still have
/// a `next`.
fn page_json(items: Vec<Value>, next: Option<Uuid>) -> Json<Value> {
    Json(json!({"items": items, "next": next}))
}

/// `UUIDv8(SHA-256(domain ‖ company ‖ key))`: the identity a keyed create derives, so a retry
/// with the key names the same record.
fn keyed_id(domain: &str, company: CompanyId, key: &str) -> Uuid {
    crate::domain::entities::value_objects::keyed_uuid(&[
        domain.as_bytes(),
        b"\0",
        company.as_uuid().as_bytes(),
        key.as_bytes(),
    ])
}

fn revision<T>(value: u64, parse: impl FnOnce(u64) -> Option<T>) -> AppResult<T> {
    parse(value).ok_or_else(|| AppError::BadRequest("A revision is a positive number".into()))
}

/// The engine a workflow route runs over, from the app state.
pub type Engine = Arc<WorkflowServices>;

pub(super) async fn protect_read(
    engine: &Engine,
    scope: crate::application::workflow::run_views::RunReadScope,
    route: &'static str,
    selection: &[u8],
    purposes: &[crate::adapters::persistence::workflow::meta_financial_http::Purpose],
) -> AppResult<crate::infra::workflow::ProtectedWorkflowRequest> {
    use crate::adapters::persistence::workflow::{
        meta_financial, meta_financial_http::RequestPlan,
    };
    let persistence = engine.request_persistence();
    let mut plan = RequestPlan::new(
        scope.company,
        scope.viewer,
        route,
        scope.run.as_uuid(),
        selection,
    );
    if meta_financial::is_restricted(persistence.pool(), scope.company, scope.run).await? {
        let authorization = engine.authorization();
        authorization
            .authorize(
                scope.company,
                scope.viewer,
                RelatedAssociation::Company,
                WorkflowOperation::ListManaged,
            )
            .await?;
        let association =
            crate::adapters::persistence::workflow::meta_financial_http::run_association(
                persistence,
                scope.company,
                scope.run,
            )
            .await?;
        authorization
            .authorize(
                scope.company,
                scope.viewer,
                association,
                WorkflowOperation::Inspect,
            )
            .await?;
        plan.add_run(persistence, scope.run, purposes).await?;
    }
    engine.protect_http_request(plan, None).await
}

pub(super) async fn protect_rerun(
    engine: &Engine,
    scope: crate::application::workflow::run_views::RunReadScope,
    key: &str,
    surface: crate::adapters::persistence::workflow::admission_binding::RunRerunSurface,
) -> AppResult<crate::infra::workflow::ProtectedWorkflowRequest> {
    use crate::adapters::persistence::workflow::{admission_binding, meta_financial_http};
    let persistence = engine.request_persistence();
    let authorization = engine.authorization();
    authorization
        .authorize(
            scope.company,
            scope.viewer,
            RelatedAssociation::Company,
            WorkflowOperation::ListManaged,
        )
        .await?;
    let association =
        meta_financial_http::run_association(persistence, scope.company, scope.run).await?;
    authorization
        .authorize(
            scope.company,
            scope.viewer,
            association,
            WorkflowOperation::Inspect,
        )
        .await?;
    let plan = admission_binding::rerun_plan(
        persistence,
        scope.company,
        scope.viewer,
        scope.run,
        key,
        surface,
    )
    .await?;
    engine.protect_http_request(plan, None).await
}

#[cfg(test)]
pub(crate) fn reconciliation_test_router(engine: Engine) -> Router {
    run_routes::<Engine>()
        .merge(selection_routes())
        .with_state(engine)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

/// Exercise the real two-position Step service read without composing the HTML run pane.
#[cfg(test)]
pub(crate) async fn step_view_test_request(
    engine: Engine,
    scope: crate::application::workflow::run_views::RunReadScope,
    execution: Uuid,
) -> AppResult<Option<crate::application::workflow::run_views::StepView>> {
    let scoped = protect_read(
        &engine,
        scope,
        "r53-isolated-step",
        execution.as_bytes(),
        &crate::adapters::persistence::workflow::meta_financial_http::STEP,
    )
    .await?;
    let result = scoped.engine.run_views().step_view(scope, execution).await;
    let closed = scoped.finish().await;
    let result = result?;
    closed?;
    Ok(result)
}

/// Test the actual query extractor, API handler, native reader and response encoding together.
#[cfg(test)]
pub(crate) async fn history_test_request(
    engine: Engine,
    scope: crate::application::workflow::run_views::RunReadScope,
    execution: Uuid,
    query: &str,
) -> Response {
    let uri = format!("/history?{query}").parse().unwrap();
    let query = match axum::extract::Query::<history::HistoryQuery>::try_from_uri(&uri) {
        Ok(query) => query,
        Err(error) => return error.into_response(),
    };
    history::read(
        axum::extract::State(engine),
        AuthenticatedUser {
            id: scope.viewer.user_id(),
        },
        axum::extract::Path((scope.company.as_uuid(), scope.run.as_uuid(), execution)),
        query,
    )
    .await
    .into_response()
}
