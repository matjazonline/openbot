//! Exact source-message destinations are independent of the bounded live conversation window.
use super::*;
use crate::{
    adapters::persistence::PostgresPersistence,
    application::workflow::{
        IdempotencyKey, WorkflowActor,
        sandbox_control::{SandboxController, SandboxInject},
    },
    domain::workflow::CompanyId,
    entities::{access_level::AccessLevel, transport::PrincipalId},
};
use sqlx::PgPool;

#[derive(Debug, Clone, Deserialize)]
pub(super) struct MessageQuery {
    pub company_id: Uuid,
    #[serde(flatten)]
    pub inbox: super::InboxSelection,
    pub thread_id: Uuid,
    pub message_id: Uuid,
}

pub(super) async fn page(
    State(companies): State<Arc<CompanyUseCases>>,
    State(pool): State<PgPool>,
    State(threads): State<Arc<ThreadUseCases>>,
    State(activity): State<Arc<dyn ThreadActivityReader>>,
    viewer: Viewer,
    Query(query): Query<MessageQuery>,
) -> AppResult<Html<String>> {
    let (company, channel) = super::inbox::load_viewable_inbox(
        &companies,
        &threads,
        &viewer,
        query.company_id,
        query.inbox,
    )
    .await?;
    let thread = threads
        .readable_thread(
            &viewer,
            channel.company_id(),
            channel.target(),
            query.thread_id,
        )
        .await?
        .ok_or_else(|| AppError::NotFound("Thread not found".into()))?;
    let message = threads
        .get_thread_message_view(
            &viewer,
            crate::use_cases::thread::ThreadReadScope::new(&channel, thread.id),
            CanonicalMessageId::new(query.message_id),
        )
        .await?
        .ok_or_else(|| AppError::NotFound("Message not found in this thread".into()))?;
    let inspectable = activity
        .inspectable_runs(query.company_id, viewer.user_id, &message.run_ids)
        .await?;
    threads.readable_inbox(&viewer, channel.scope()).await?;
    let choices = if company.sandbox_display.is_some() {
        PostgresPersistence::new(pool)
            .sandbox_reply_choices(
                CompanyId::new(company.id),
                viewer.user_id,
                channel.target(),
                thread.id,
                query.message_id,
            )
            .await?
    } else {
        Vec::new()
    };
    Ok(Html(pages::workflow_source_message_page(
        &message,
        &viewer.email,
        pages::MessageScope {
            company_id: query.company_id,
            target: channel.target(),
        },
        pages::RunLinkAccess::Authorized(&inspectable),
        &choices,
    )))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SandboxReplyForm {
    author: Uuid,
    body: String,
    content_level: i16,
    command_key: String,
}

pub(super) async fn sandbox_reply(
    State(companies): State<Arc<CompanyUseCases>>,
    State(pool): State<PgPool>,
    State(threads): State<Arc<ThreadUseCases>>,
    viewer: Viewer,
    Query(query): Query<MessageQuery>,
    Form(form): Form<SandboxReplyForm>,
) -> AppResult<axum::response::Redirect> {
    let (company, inbox) = super::inbox::load_viewable_inbox(
        &companies,
        &threads,
        &viewer,
        query.company_id,
        query.inbox,
    )
    .await?;
    let message = CanonicalMessageId::new(query.message_id);
    threads
        .get_thread_message_view(
            &viewer,
            crate::use_cases::thread::ThreadReadScope::new(&inbox, query.thread_id),
            message,
        )
        .await?
        .ok_or_else(|| AppError::NotFound("Message not found in this thread".into()))?;
    let outcome = threads
        .inject_sandbox(
            &PostgresPersistence::new(pool),
            SandboxController::Operator(WorkflowActor::authenticated(viewer.user_id)?),
            SandboxInject {
                company: CompanyId::new(company.id),
                target: inbox.target(),
                author: PrincipalId::new(form.author),
                target_thread_id: Some(query.thread_id),
                reply_to: Some(message),
                subject: None,
                body: form.body,
                content_level: AccessLevel::try_from(form.content_level)
                    .map_err(|error| AppError::BadRequest(error.into()))?,
                mentions: vec![],
                key: IdempotencyKey::parse(form.command_key)?,
            },
        )
        .await?;
    if !outcome.accepted {
        return Err(AppError::NotFound(
            "Eligible sandbox reply not found".into(),
        ));
    }
    Ok(axum::response::Redirect::to(&format!(
        "/ui?company_id={}&{}&thread_id={}",
        company.id,
        pages::inbox_target_query(inbox.target()),
        query.thread_id,
    )))
}
