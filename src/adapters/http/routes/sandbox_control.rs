use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{FromRef, Path, State},
    routing::post,
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::{
    adapters::{http::auth::AuthenticatedUser, persistence::PostgresPersistence},
    app_error::{AppError, AppResult},
    application::workflow::{
        IdempotencyKey, WorkflowActor,
        sandbox_control::{
            SandboxController, SandboxDecision, SandboxDecisionStore, SandboxInject,
            SandboxScheduleFire,
        },
    },
    domain::workflow::CompanyId,
    entities::{
        access_level::AccessLevel, address::AddressTarget, room_addressing::MentionSpan,
        transport::PrincipalId,
    },
    infra::{config::AppConfig, workflow::WorkflowServices},
    use_cases::thread::ThreadUseCases,
};

pub(super) fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
    PgPool: FromRef<S>,
    Arc<ThreadUseCases>: FromRef<S>,
    Arc<WorkflowServices>: FromRef<S>,
    Arc<AppConfig>: FromRef<S>,
{
    Router::new()
        .route(
            "/api/companies/{company}/sandbox/inject",
            post(inject_message),
        )
        .route(
            "/api/companies/{company}/sandbox/schedules/{schedule}/fire",
            post(fire_schedule),
        )
        .route(
            "/api/companies/{company}/sandbox/reply/{message}",
            post(reply_message),
        )
        .route(
            "/api/companies/{company}/sandbox/decisions/{decision}",
            post(submit_decision),
        )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InjectMessage {
    desk: Option<Uuid>,
    inbox_principal: Option<Uuid>,
    author: Uuid,
    thread: Option<Uuid>,
    subject: Option<String>,
    body: String,
    content_level: i16,
    #[serde(default)]
    mentions: Vec<MentionSpan>,
    command_key: String,
}

async fn inject_message(
    user: AuthenticatedUser,
    Path(company): Path<Uuid>,
    State(pool): State<PgPool>,
    State(threads): State<Arc<ThreadUseCases>>,
    Json(command): Json<InjectMessage>,
) -> AppResult<Json<Value>> {
    accept_message(user, company, pool, &threads, command, None).await
}

async fn reply_message(
    user: AuthenticatedUser,
    Path((company, message)): Path<(Uuid, Uuid)>,
    State(pool): State<PgPool>,
    State(threads): State<Arc<ThreadUseCases>>,
    Json(command): Json<InjectMessage>,
) -> AppResult<Json<Value>> {
    accept_message(
        user,
        company,
        pool,
        &threads,
        command,
        Some(crate::entities::message::CanonicalMessageId::new(message)),
    )
    .await
}

async fn accept_message(
    user: AuthenticatedUser,
    company: Uuid,
    pool: PgPool,
    threads: &ThreadUseCases,
    command: InjectMessage,
    reply_to: Option<crate::entities::message::CanonicalMessageId>,
) -> AppResult<Json<Value>> {
    let store = PostgresPersistence::new(pool);
    let target =
        AddressTarget::from_parts(command.desk, command.inbox_principal.map(PrincipalId::new))
            .ok_or_else(|| AppError::BadRequest("Choose exactly one sandbox destination".into()))?;
    let result = threads
        .inject_sandbox(
            &store,
            SandboxController::Operator(WorkflowActor::authenticated(user.id)?),
            SandboxInject {
                company: CompanyId::new(company),
                target,
                author: PrincipalId::new(command.author),
                target_thread_id: command.thread,
                reply_to,
                subject: command.subject,
                body: command.body,
                content_level: AccessLevel::try_from(command.content_level)
                    .map_err(|error| AppError::BadRequest(error.into()))?,
                mentions: command.mentions,
                key: IdempotencyKey::parse(command.command_key)?,
            },
        )
        .await?;
    if !result.accepted {
        return Err(AppError::NotFound(
            "Eligible sandbox destination not found".into(),
        ));
    }
    Ok(Json(json!({
        "message_id": result.canonical_message_id.map(|message| message.as_uuid()),
        "thread_id": result.thread.map(|thread| thread.id),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FireSchedule {
    command_key: String,
}

async fn fire_schedule(
    user: AuthenticatedUser,
    Path((company, schedule)): Path<(Uuid, Uuid)>,
    State(workflow): State<Arc<WorkflowServices>>,
    Json(command): Json<FireSchedule>,
) -> AppResult<Json<Value>> {
    let occurrence = workflow
        .fire_sandbox_schedule(
            SandboxController::Operator(WorkflowActor::authenticated(user.id)?),
            &SandboxScheduleFire {
                company: CompanyId::new(company),
                schedule,
                key: IdempotencyKey::parse(command.command_key)?,
            },
        )
        .await?;
    Ok(Json(json!({"occurrence_id": occurrence})))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Decide {
    reviewer: Uuid,
    command_key: String,
    revision: i64,
    artifact: String,
    choice: String,
    feedback: String,
    data: Value,
    content_level: i16,
}

async fn submit_decision(
    user: AuthenticatedUser,
    Path((company, decision)): Path<(Uuid, Uuid)>,
    State(pool): State<PgPool>,
    State(config): State<Arc<AppConfig>>,
    Json(command): Json<Decide>,
) -> AppResult<Json<Value>> {
    use crate::application::workflow::decisions::{
        DecisionCommandKey, DecisionDisposition, DecisionId,
    };
    let store = PostgresPersistence::new(pool).with_app_domain(&config.app_domain_name);
    let submitted = store
        .submit_sandbox_decision(
            SandboxController::Operator(WorkflowActor::authenticated(user.id)?),
            SandboxDecision {
                company: CompanyId::new(company),
                decision: DecisionId(decision),
                reviewer: PrincipalId::new(command.reviewer),
                key: DecisionCommandKey::parse(command.command_key)?,
                revision: command.revision,
                artifact: command.artifact,
                choice: command.choice,
                feedback: command.feedback,
                data: command.data,
                content_level: command
                    .content_level
                    .try_into()
                    .map_err(|error: &'static str| AppError::BadRequest(error.into()))?,
            },
        )
        .await?;
    Ok(Json(json!({
        "revision": submitted.revision,
        "replayed": submitted.disposition == DecisionDisposition::Replayed,
        "successor_execution_id": submitted.successor.map(|next| next.execution.as_uuid()),
    })))
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use crate::adapters::{
        http::{auth::require_auth, session::SessionAuthority},
        persistence::test_support::thread_use_cases,
    };
    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode, header},
    };
    use tower::ServiceExt;

    #[derive(Clone)]
    struct ControlState {
        pool: PgPool,
        threads: Arc<ThreadUseCases>,
        workflow: Arc<WorkflowServices>,
        config: Arc<AppConfig>,
    }

    impl FromRef<ControlState> for PgPool {
        fn from_ref(state: &ControlState) -> Self {
            state.pool.clone()
        }
    }

    impl FromRef<ControlState> for Arc<ThreadUseCases> {
        fn from_ref(state: &ControlState) -> Self {
            state.threads.clone()
        }
    }

    impl FromRef<ControlState> for Arc<WorkflowServices> {
        fn from_ref(state: &ControlState) -> Self {
            state.workflow.clone()
        }
    }

    impl FromRef<ControlState> for Arc<AppConfig> {
        fn from_ref(state: &ControlState) -> Self {
            state.config.clone()
        }
    }

    pub(crate) struct SandboxControlHarness {
        app: Router,
        sessions: Arc<SessionAuthority>,
    }

    impl SandboxControlHarness {
        pub(crate) fn new(
            persistence: &PostgresPersistence,
            workflow: Arc<WorkflowServices>,
        ) -> Self {
            let config = Arc::new(AppConfig {
                app_domain_name: "agents.test".into(),
                ..AppConfig::for_test()
            });
            let sessions = Arc::new(SessionAuthority::for_test(&config));
            let app = router()
                .route_layer(axum::middleware::from_fn_with_state(
                    sessions.clone(),
                    require_auth,
                ))
                .with_state(ControlState {
                    pool: persistence.pool().clone(),
                    threads: Arc::new(thread_use_cases(persistence, &config.app_domain_name)),
                    workflow,
                    config,
                });
            Self { app, sessions }
        }

        pub(crate) async fn submit(
            &self,
            path: &str,
            actor: Option<Uuid>,
            body: Value,
        ) -> (StatusCode, Value) {
            let mut request = Request::post(path).header(header::CONTENT_TYPE, "application/json");
            if let Some(user) = actor {
                let cookie = self.sessions.cookie_for_test(user).await;
                request = request.header(header::COOKIE, format!("session={}", cookie.value()));
            }
            let response = self
                .app
                .clone()
                .oneshot(request.body(Body::from(body.to_string())).unwrap())
                .await
                .unwrap();
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
            (
                status,
                serde_json::from_slice(&bytes).unwrap_or(Value::Null),
            )
        }
    }
}
