//! Human decisions (05-D1 amended by D2–D4). Current caller accounts and applicable effect
//! accounts precede company → member/principal → run → association → execution → job → wait
//! → decision. History and discussion require only current viewer authority; a fresh submission
//! collects final-response accounts only when its actual completion can create that effect.
use super::*;
use crate::application::workflow::{
    activation::*,
    binding::ConfiguredBinding,
    decisions::*,
    waits::{ParkedWorkflow, WaitFailureReason},
};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};
use std::time::Duration;

#[async_trait]
impl WorkflowDecisions for PostgresPersistence {
    async fn park_decision(
        &self,
        scope: ActivationRequest,
        notices: &DecisionNotices,
    ) -> AppResult<Option<ParkedWorkflow>> {
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut tx = self.pool.begin().await?;
            reviewer_accounts::prelock_business_on(&mut tx, scope).await?;
            let parked = Box::pin(park_on(&mut tx, scope, notices)).await?;
            tx.commit().await?;
            Ok(parked)
        })
        .await
        .map_err(|_| lease::timed_out())?
    }
    async fn submit_decision(&self, command: SubmitDecision) -> AppResult<DecisionSubmission> {
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut tx = self.pool.begin().await?;
            let submitted = Box::pin(submit_on(
                &mut tx,
                self.app_domain(),
                &command,
                self.channel_reply_notices(),
            ))
            .await?;
            tx.commit().await.map_err(closed_at_commit)?;
            Ok(submitted)
        })
        .await
        .map_err(|_| lease::timed_out())?
    }
    async fn add_decision_comment(
        &self,
        command: AddDecisionComment,
    ) -> AppResult<DecisionComment> {
        command.validate()?;
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut tx = self.pool.begin().await?;
            let comment = comment_on(&mut tx, &command).await?;
            tx.commit().await?;
            Ok(comment)
        })
        .await
        .map_err(|_| lease::timed_out())?
    }
    async fn read_decision(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        decision: DecisionId,
    ) -> AppResult<DecisionView> {
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut tx = self.pool.begin().await?;
            let view = read_on(&mut tx, company, actor, decision).await?;
            tx.commit().await?;
            Ok(view)
        })
        .await
        .map_err(|_| lease::timed_out())?
    }
}

/// Typed settlement failure so interactive callbacks never parse error text (WM-P01-D1 §D1.5).
#[derive(Debug)]
pub(crate) enum DecisionSubmitFailure {
    Closed,
    StalePrompt,
    RetryAccountPrelock,
    Unauthorized,
    InvalidAction(String),
    TransientDb(AppError),
    Internal(AppError),
}

impl DecisionSubmitFailure {
    pub(crate) fn into_app_error(self) -> AppError {
        match self {
            Self::Closed => closed(),
            Self::StalePrompt | Self::RetryAccountPrelock => stale(),
            Self::Unauthorized => missing(),
            Self::InvalidAction(detail) => AppError::BadRequest(detail),
            Self::TransientDb(error) | Self::Internal(error) => error,
        }
    }
}

fn classify_submit_app_error(error: AppError) -> DecisionSubmitFailure {
    match error {
        AppError::NotFound(_) | AppError::Forbidden(_) => DecisionSubmitFailure::Unauthorized,
        AppError::BadRequest(detail) => DecisionSubmitFailure::InvalidAction(detail),
        AppError::DatabaseTimeout(_) => DecisionSubmitFailure::TransientDb(error),
        other => DecisionSubmitFailure::Internal(other),
    }
}

fn classify_submit_sqlx_error(error: sqlx::Error) -> DecisionSubmitFailure {
    if is_transient_sqlx_error(&error) {
        DecisionSubmitFailure::TransientDb(AppError::from(error))
    } else {
        classify_submit_app_error(AppError::from(error))
    }
}

pub(crate) fn is_transient_sqlx_error(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(|db| db.code())
        .is_some_and(|code| matches!(code.as_ref(), "55P03" | "57014" | "40001" | "40P01"))
}

pub(crate) fn is_check_violation_error(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(|db| db.code())
        .is_some_and(|code| code == "23514")
}

/// The deferred wait guard refuses a settlement that crossed a deadline before commit.
fn closed_at_commit(error: sqlx::Error) -> AppError {
    if is_check_violation_error(&error) {
        return closed();
    }
    AppError::from(error)
}
fn closed() -> AppError {
    AppError::Conflict("Workflow decision is closed".into())
}
fn stale() -> AppError {
    AppError::Conflict("Workflow decision revision or artifact is stale".into())
}

/// A reviewer's required notice disposition at park time.
enum ReviewerNotice {
    Email(String),
    OptedOut,
    SandboxStandin,
}

pub(super) struct Reviewer {
    principal_id: Uuid,
    notice: ReviewerNotice,
}
#[derive(sqlx::FromRow)]
struct ReviewerRow {
    user_id: Uuid,
    principal_id: Uuid,
    email: String,
}
#[derive(sqlx::FromRow)]
pub(super) struct NoticeContext {
    company_id: Uuid,
    title: String,
    company_label: String,
    correlation_id: Uuid,
}

async fn park_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActivationRequest,
    notices: &DecisionNotices,
) -> AppResult<Option<ParkedWorkflow>> {
    let Some(run) = waits::lock(tx, scope, waits::LockPurpose::BusinessPark).await? else {
        return Ok(None);
    };
    if let Some(wait) = waits::row(tx, scope, waits::WaitSelection::Decision).await? {
        return Ok(Some(ParkedWorkflow {
            wait: WaitId::new(wait.id),
            deadline: wait.deadline,
        }));
    }
    let now = waits::now(tx).await?;
    if !matches!(run.state.as_str(), "queued" | "running") || run.deadline <= now {
        return Ok(None);
    }
    let binding = admission_binding::read_saved_binding(
        tx,
        scope.company,
        WorkflowBindingId::new(run.binding_id),
        scope.run.as_uuid(),
    )
    .await?;
    let pending_recovery::Pending::Ready(activation) =
        pending_recovery::activate(tx, scope).await?
    else {
        return Ok(None);
    };
    if binding
        .bundle()
        .compiled()
        .graph()
        .definition()
        .steps
        .get(&activation.step)
        .is_none_or(|step| step.step_type.as_str() != "decision.human")
    {
        return Ok(None);
    }
    // An unparsable deadline, or one already past, never parks (05-D2 §4.2).
    let spec = match specification(binding.bundle(), &activation) {
        Ok(spec) if spec.deadline > now => spec,
        _ => {
            pending_recovery::settle(tx, scope, pending_recovery::PendingFailure::InvalidInput)
                .await?;
            return Ok(None);
        }
    };
    let deadline = spec.deadline.min(run.deadline);
    let decision = Uuid::new_v4();
    let preparation = ReviewerPreparation {
        scope,
        notices,
        activation: &activation,
        spec: &spec,
        decision,
        deadline,
    };
    let Some(reviewers) = Box::pin(prepare_reviewers_on(tx, preparation)).await? else {
        return unavailable(tx, scope).await;
    };
    let chat_card = Box::pin(prepare_chat_card_on(
        tx,
        ChatCardRequest {
            scope,
            notices,
            step: &activation.step,
            spec: &spec,
            decision,
            deadline,
            reviewers: &reviewers,
        },
    ))
    .await?;
    // Boxing keeps the compound transactional park below the stock test-thread stack budget.
    Box::pin(write_park_on(
        tx,
        DecisionPark {
            scope,
            decision,
            deadline,
            proposal_digest: &spec.proposal_digest,
            reviewers,
            chat_card,
        },
    ))
    .await
}

struct DecisionPark<'a> {
    scope: ActivationRequest,
    decision: Uuid,
    deadline: DateTime<Utc>,
    proposal_digest: &'a str,
    reviewers: PreparedReviewers,
    chat_card: Option<ComposedDecisionChatCard>,
}

async fn write_park_on(
    tx: &mut Transaction<'_, Postgres>,
    write: DecisionPark<'_>,
) -> AppResult<Option<ParkedWorkflow>> {
    let DecisionPark {
        scope,
        decision,
        deadline,
        proposal_digest,
        reviewers,
        chat_card,
    } = write;
    let followed = matches!(&reviewers, PreparedReviewers::Follow);
    let wait = Uuid::new_v4();
    let intent = json!({"version":1,"kind":"wait_registered","wait_id":wait,"run_id":scope.run.as_uuid(),"execution_id":scope.execution.as_uuid()});
    let deadline: DateTime<Utc> = sqlx::query_scalar("INSERT INTO workflow_waits(company_id,run_id,execution_id,id,reason,deadline,created_at,notification_intent) VALUES($1,$2,$3,$4,'decision',$5,clock_timestamp(),$6) RETURNING deadline")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(wait).bind(deadline).bind(intent).fetch_one(&mut **tx).await?;
    sqlx::query("INSERT INTO workflow_decisions(company_id,run_id,execution_id,id,wait_id,subject_kind,proposal_digest) VALUES($1,$2,$3,$4,$5,'business',$6)")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).bind(decision).bind(wait).bind(proposal_digest).execute(&mut **tx).await?;
    match reviewers {
        PreparedReviewers::Follow => follow_reviewers::park_on(tx, scope, decision).await?,
        PreparedReviewers::Synchronous {
            reviewers,
            composed,
        } => {
            insert_reviewers(tx, scope.company, decision, &reviewers, &composed).await?;
        }
    }
    if let Some(chat_card) = &chat_card {
        insert_chat_card_on(tx, chat_card).await?;
    }
    decision_information::refresh_on(tx, scope.company, decision).await?;
    completion_job::finish(tx, scope, completion_job::CompletionOwner::Pure).await?;
    sqlx::query("UPDATE workflow_runs SET state='waiting',waiting_reason='decision' WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).execute(&mut **tx).await?;
    waits::audit(tx, scope, "decision_opened").await?;
    if followed {
        Box::pin(escalations::assignment_changed_on(
            tx,
            scope.company,
            decision,
        ))
        .await?;
    }
    Ok(Some(ParkedWorkflow {
        wait: WaitId::new(wait),
        deadline,
    }))
}

enum PreparedReviewers {
    Follow,
    Synchronous {
        reviewers: Vec<Reviewer>,
        composed: Vec<Option<crate::transport::NewStandaloneDelivery>>,
    },
}

struct ReviewerPreparation<'a> {
    scope: ActivationRequest,
    notices: &'a DecisionNotices,
    activation: &'a ActivatedExecution,
    spec: &'a DecisionSpecification,
    decision: Uuid,
    deadline: DateTime<Utc>,
}

async fn prepare_reviewers_on(
    tx: &mut Transaction<'_, Postgres>,
    request: ReviewerPreparation<'_>,
) -> AppResult<Option<PreparedReviewers>> {
    let ReviewerPreparation {
        scope,
        notices,
        activation,
        spec,
        decision,
        deadline,
    } = request;
    if follow_reviewers::enabled(spec.reviewers_follow_role, &spec.reviewers) {
        return Ok(Some(PreparedReviewers::Follow));
    }
    let selected = match super::reviewer_resolution::resolve_on(tx, scope, &spec.reviewers).await {
        Ok(selected) => selected,
        Err(AppError::BadRequest(_) | AppError::WorkflowRole(_)) => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let mut reviewers = Vec::with_capacity(selected.len());
    for principal in selected {
        match eligible_reviewer(tx, scope, principal).await? {
            Some(reviewer) => reviewers.push(reviewer),
            None => return Ok(None),
        }
    }
    let context: NoticeContext = sqlx::query_as("SELECT run.company_id,version.title,company.name AS company_label,run.correlation_id FROM workflow_runs AS run JOIN workflow_versions AS version ON version.company_id=run.company_id AND version.workflow_id=run.workflow_id AND version.id=run.version_id JOIN companies AS company ON company.id=run.company_id WHERE run.company_id=$1 AND run.id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).fetch_one(&mut **tx).await?;
    let composed = match compose_notices(
        notices,
        &reviewers,
        &context,
        &activation.step,
        decision,
        deadline,
    ) {
        Ok(deliveries) => deliveries,
        Err(AppError::BadRequest(_)) => return Ok(None),
        Err(error) => return Err(error),
    };
    Ok(Some(PreparedReviewers::Synchronous {
        reviewers,
        composed,
    }))
}

#[derive(sqlx::FromRow)]
struct ChatCardRunContext {
    company_id: Uuid,
    title: String,
    company_label: String,
    correlation_id: Uuid,
    delivery_policy: String,
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    thread_id: Option<Uuid>,
    root_run_id: Uuid,
    is_room: bool,
}

#[derive(sqlx::FromRow)]
struct SourceChatBindingRow {
    binding_id: Uuid,
    installation_id: Option<Uuid>,
    transport: String,
    external_endpoint_key: String,
    external_conversation_kind: Option<String>,
}

async fn load_chat_card_run_context_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActivationRequest,
) -> AppResult<ChatCardRunContext> {
    sqlx::query_as(
        "SELECT run.company_id, version.title, company.name AS company_label, run.correlation_id, \
                run.delivery_policy, run.channel_id, run.principal_id, run.thread_id, \
                budget.root_run_id, \
                COALESCE(channel.kind = 'room', false) AS is_room \
           FROM workflow_runs AS run \
           JOIN workflow_versions AS version \
             ON version.company_id = run.company_id \
            AND version.workflow_id = run.workflow_id \
            AND version.id = run.version_id \
           JOIN companies AS company ON company.id = run.company_id \
           JOIN workflow_run_budgets AS budget \
             ON budget.company_id = run.company_id AND budget.run_id = run.id \
           LEFT JOIN channels AS channel \
             ON channel.company_id = run.company_id AND channel.id = run.channel_id \
          WHERE run.company_id = $1 AND run.id = $2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(&mut **tx)
    .await
    .map_err(AppError::from)
}

async fn resolve_trigger_message_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActivationRequest,
    root_run_id: Uuid,
) -> AppResult<Option<Uuid>> {
    if let Some(source) =
        super::channel_call_source::enclosing_call_source_on(tx, scope.company, scope.run).await?
    {
        return Ok(Some(source));
    }
    sqlx::query_scalar(
        "SELECT intent.message_id \
           FROM workflow_message_intent_bindings AS outcome \
           JOIN workflow_message_intents AS intent \
             ON (intent.company_id, intent.id) = (outcome.company_id, outcome.intent_id) \
          WHERE outcome.company_id = $1 AND outcome.run_id = $2 \
          LIMIT 1",
    )
    .bind(scope.company.as_uuid())
    .bind(root_run_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)
}

async fn resolve_source_chat_binding_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: Uuid,
    source_message_id: Uuid,
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
) -> AppResult<Option<SourceChatBindingRow>> {
    let active_select = crate::adapters::persistence::integration::active_binding_select();
    let binding_query = format!(
        "WITH origin AS ( \
             SELECT mapping.company_id, mapping.binding_id \
               FROM external_messages AS mapping \
               JOIN channel_bindings AS binding \
                 ON binding.company_id = mapping.company_id AND binding.id = mapping.binding_id \
              WHERE mapping.company_id = $1 \
                AND mapping.message_id = $2 \
                AND binding.channel_id IS NOT DISTINCT FROM $3::uuid \
                AND binding.principal_id IS NOT DISTINCT FROM $4::uuid \
              ORDER BY mapping.created_at ASC, mapping.id ASC \
              LIMIT 1 \
         ) \
         SELECT active.id AS binding_id, active.installation_id, active.transport, \
                active.external_endpoint_key, active.external_conversation_kind \
           FROM origin \
           JOIN ({active_select}) AS active \
             ON active.company_id = origin.company_id AND active.id = origin.binding_id \
          WHERE active.transport IN ('slack', 'microsoft_teams')"
    );
    sqlx::query_as::<_, SourceChatBindingRow>(&binding_query)
        .bind(company_id)
        .bind(source_message_id)
        .bind(channel_id)
        .bind(principal_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)
}

struct ChatCardRequest<'a> {
    scope: ActivationRequest,
    notices: &'a DecisionNotices,
    step: &'a StepId,
    spec: &'a DecisionSpecification,
    decision: Uuid,
    deadline: DateTime<Utc>,
    reviewers: &'a PreparedReviewers,
}

/// Whether the people who read `kind` can review this decision (fix-review D2.1). A card carries
/// the workflow title, the step, the decision page link and buttons, so it goes only where its
/// readers act on it: a private or standard channel a manager bound to the desk, or a direct
/// message with a reviewer. Never a WhatsApp number (its reader is a customer) or a public or
/// shared channel (anyone may read it).
async fn card_audience_reviews_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActivationRequest,
    kind: Option<crate::entities::transport::ExternalConversationKind>,
    source_message_id: Uuid,
    reviewers: &PreparedReviewers,
) -> AppResult<bool> {
    use crate::entities::transport::ExternalConversationKind;
    match kind {
        Some(
            ExternalConversationKind::PrivateChannel | ExternalConversationKind::StandardChannel,
        ) => Ok(true),
        Some(ExternalConversationKind::DirectMessage) => {
            let author: Option<Uuid> = sqlx::query_scalar(
                "SELECT author.id FROM messages AS message \
                   JOIN principals AS author \
                     ON author.company_id = message.company_id \
                    AND author.id = message.author_principal_id AND author.kind = 'person' \
                  WHERE message.company_id = $1 AND message.id = $2",
            )
            .bind(scope.company.as_uuid())
            .bind(source_message_id)
            .fetch_optional(&mut **tx)
            .await?;
            let Some(author) = author else {
                return Ok(false);
            };
            match reviewers {
                PreparedReviewers::Synchronous { reviewers, .. } => Ok(reviewers
                    .iter()
                    .any(|reviewer| reviewer.principal_id == author)),
                PreparedReviewers::Follow => Ok(sqlx::query_scalar(
                    "SELECT workflow_follow_reviewer_eligible($1, $2, $3)",
                )
                .bind(scope.company.as_uuid())
                .bind(scope.run.as_uuid())
                .bind(author)
                .fetch_one(&mut **tx)
                .await?),
            }
        }
        Some(
            ExternalConversationKind::PublicChannel | ExternalConversationKind::WhatsappNumber,
        )
        | None => Ok(false),
    }
}

/// Resolves and composes one approval card for the chat conversation that originated this
/// `decision.human` run (FXC-P01 D1). Emits `None` for `in_app_only` runs, rooms, non-chat
/// triggers (email, schedule, webhook, watcher, manual), inactive chat bindings, and
/// conversations whose readers cannot review (`card_audience_reviews_on`).
async fn prepare_chat_card_on(
    tx: &mut Transaction<'_, Postgres>,
    request: ChatCardRequest<'_>,
) -> AppResult<Option<ComposedDecisionChatCard>> {
    use crate::entities::transport::{
        ChannelBindingId, ExternalConversationKind, ExternalEndpointKey, InstallationId,
        PrincipalId, TransportKind,
    };
    use std::str::FromStr;
    let ChatCardRequest {
        scope,
        notices,
        step,
        spec,
        decision,
        deadline,
        reviewers,
    } = request;

    let ctx = load_chat_card_run_context_on(tx, scope).await?;
    if ctx.delivery_policy == "in_app_only" || ctx.is_room {
        return Ok(None);
    }
    let Some(target) =
        AddressTarget::from_parts(ctx.channel_id, ctx.principal_id.map(PrincipalId::new))
    else {
        return Ok(None);
    };
    let Some(thread_id) = ctx.thread_id else {
        return Ok(None);
    };
    let Some(source_message_id) = resolve_trigger_message_on(tx, scope, ctx.root_run_id).await?
    else {
        return Ok(None);
    };
    let Some(binding) = resolve_source_chat_binding_on(
        tx,
        scope.company.as_uuid(),
        source_message_id,
        ctx.channel_id,
        ctx.principal_id,
    )
    .await?
    else {
        return Ok(None);
    };
    let Some(installation_id) = binding.installation_id.map(InstallationId::new) else {
        return Ok(None);
    };
    let transport = TransportKind::from_str(&binding.transport)
        .map_err(|error| AppError::Internal(format!("Invalid chat binding transport: {error}")))?;
    let binding_id = ChannelBindingId::new(binding.binding_id);
    let external_endpoint_key = ExternalEndpointKey::parse(binding.external_endpoint_key)
        .map_err(|error| AppError::Internal(format!("Invalid chat binding endpoint: {error}")))?;
    let conversation_kind = binding
        .external_conversation_kind
        .as_deref()
        .map(ExternalConversationKind::from_str)
        .transpose()
        .map_err(|error| {
            AppError::Internal(format!("Invalid chat binding conversation_kind: {error}"))
        })?;
    if !card_audience_reviews_on(tx, scope, conversation_kind, source_message_id, reviewers).await?
    {
        return Ok(None);
    }
    let (mapped_thread, first_message) =
        crate::adapters::persistence::thread::external::outbound_thread_placement_on(
            tx,
            ctx.company_id,
            binding_id,
            thread_id,
        )
        .await?;
    let external_thread_key = crate::transport::derive_outbound_thread_key(
        transport,
        &external_endpoint_key,
        conversation_kind,
        mapped_thread.as_ref(),
        first_message.as_ref(),
    );

    match notices.compose_chat_card(&DecisionChatCard {
        company: ctx.company_id,
        target,
        decision,
        proposal_digest: &spec.proposal_digest,
        correlation: ctx.correlation_id,
        workflow_title: &ctx.title,
        step,
        company_label: &ctx.company_label,
        deadline,
        choices: &spec.choices,
        feedback_required: &spec.feedback_required,
        transport,
        installation_id,
        binding_id,
        external_endpoint_key,
        external_thread_key,
        conversation_kind,
    }) {
        Ok(composed) => Ok(Some(composed)),
        Err(error) => {
            tracing::warn!(
                company_id = %ctx.company_id,
                decision_id = %decision,
                binding_id = %binding_id,
                transport = transport.as_str(),
                error = %error,
                "Could not compose chat approval card; email notices still stand"
            );
            Ok(None)
        }
    }
}

async fn insert_chat_card_on(
    tx: &mut PgConnection,
    card: &ComposedDecisionChatCard,
) -> AppResult<()> {
    let crate::transport::DeliveryCreation::Created(delivery_id) =
        crate::adapters::persistence::delivery::enqueue::insert_binding_notification_delivery_on(
            tx,
            &card.delivery,
        )
        .await?
    else {
        return Ok(());
    };
    let pending = &card.pending_prompt;
    sqlx::query(
        r#"INSERT INTO message_delivery_interactive_prompts (
               delivery_id, company_id, prompt_id, binding_id, transport, prompt_kind,
               decision_id, expected_revision, expected_artifact, external_thread_key
           ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)"#,
    )
    .bind(delivery_id.as_uuid())
    .bind(pending.company_id)
    .bind(pending.prompt_id.as_uuid())
    .bind(pending.binding_id.as_uuid())
    .bind(pending.transport.as_str())
    .bind(pending.prompt_kind.as_str())
    .bind(pending.decision_binding.decision_id)
    .bind(pending.decision_binding.expected_revision)
    .bind(pending.decision_binding.expected_artifact.as_str())
    .bind(pending.external_thread_key.as_ref().map(|k| k.as_str()))
    .execute(&mut *tx)
    .await?;
    Ok(())
}

pub(super) async fn insert_reviewers(
    tx: &mut PgConnection,
    company: CompanyId,
    decision: Uuid,
    reviewers: &[Reviewer],
    composed: &[Option<crate::transport::NewStandaloneDelivery>],
) -> AppResult<()> {
    for (ordinal, (reviewer, delivery)) in reviewers.iter().zip(composed.iter()).enumerate() {
        // The delivery first, then the immutable reviewer row that carries its id (05-D3 §3.1);
        // an opted-out reviewer's row records the opt-out instead, which the guard checks against
        // the preference row this transaction holds `FOR SHARE` (P08-D4 F076).
        let notice = match delivery {
            Some(delivery) => {
                let crate::transport::DeliveryCreation::Created(notice) =
                    crate::adapters::persistence::delivery::enqueue::insert_standalone_delivery_on(
                        tx, delivery,
                    )
                    .await?
                else {
                    return Err(invalid());
                };
                Some(notice.as_uuid())
            }
            None => None,
        };
        sqlx::query("INSERT INTO workflow_decision_reviewers
            (company_id,decision_id,ordinal,principal_id,notice_delivery_id,notice_opted_out,sandbox_standin)
            VALUES($1,$2,$3,$4,$5,$6,$7)")
            .bind(company.as_uuid()).bind(decision).bind(i16::try_from(ordinal).map_err(|_| invalid())?)
            .bind(reviewer.principal_id).bind(notice)
            .bind(matches!(reviewer.notice, ReviewerNotice::OptedOut))
            .bind(matches!(reviewer.notice, ReviewerNotice::SandboxStandin))
            .execute(&mut *tx).await?;
    }
    Ok(())
}

/// Compose all notices before writing anything, so deterministic errors settle without a park.
/// A reviewer who opted out of decision email gets none (P08-Q8): `None` in their place.
pub(super) fn compose_notices(
    notices: &DecisionNotices,
    reviewers: &[Reviewer],
    context: &NoticeContext,
    step: &StepId,
    decision: Uuid,
    deadline: DateTime<Utc>,
) -> AppResult<Vec<Option<crate::transport::NewStandaloneDelivery>>> {
    reviewers
        .iter()
        .map(|reviewer| {
            let ReviewerNotice::Email(email) = &reviewer.notice else {
                return Ok(None);
            };
            notices
                .compose(&DecisionNotice {
                    company: context.company_id,
                    decision,
                    principal: reviewer.principal_id,
                    recipient: email.clone().into(),
                    correlation: context.correlation_id,
                    workflow_title: &context.title,
                    step,
                    company_label: &context.company_label,
                    deadline,
                })
                .map(Some)
        })
        .collect()
}

/// `decision.reviewer_unavailable`: the run fails unrouted, nothing parks (05-D2 §7.1).
async fn unavailable(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActivationRequest,
) -> AppResult<Option<ParkedWorkflow>> {
    pending_recovery::settle(
        tx,
        scope,
        pending_recovery::PendingFailure::ReviewerUnavailable,
    )
    .await?;
    Ok(None)
}

/// Park-time assignment check, configuration validation without locks (05-D2 §9.3): a company
/// member's person principal who can see the run's association; owner or admin on a
/// channel-less run. Submission rechecks the same rules under the §8 locks.
///
/// The reviewer's decision-email preference is read `FOR SHARE` after the member and principal
/// (P08-Q8): an opt-out recorded on the reviewer row stays true until the park commits. No row
/// is the default, email on.
async fn eligible_reviewer(
    db: &mut PgConnection,
    scope: ActivationRequest,
    principal: Uuid,
) -> AppResult<Option<Reviewer>> {
    let standin: bool = sqlx::query_scalar(
        "SELECT NOT company_is_production($1) AND workflow_follow_reviewer_eligible($1,$3,$2)",
    )
    .bind(scope.company.as_uuid())
    .bind(principal)
    .bind(scope.run.as_uuid())
    .fetch_one(&mut *db)
    .await?;
    if standin {
        return Ok(Some(Reviewer {
            principal_id: principal,
            notice: ReviewerNotice::SandboxStandin,
        }));
    }
    let Some(row) = eligible_reviewer_row(db, scope, principal).await? else {
        return Ok(None);
    };
    let decision_email: Option<bool> = sqlx::query_scalar("SELECT decision_email_enabled FROM user_notification_preferences WHERE user_id=$1 FOR SHARE")
        .bind(row.user_id).fetch_optional(&mut *db).await?;
    Ok(Some(Reviewer {
        principal_id: row.principal_id,
        notice: if decision_email.unwrap_or(true) {
            ReviewerNotice::Email(row.email)
        } else {
            ReviewerNotice::OptedOut
        },
    }))
}

async fn eligible_reviewer_row(
    db: &mut PgConnection,
    scope: ActivationRequest,
    principal: Uuid,
) -> AppResult<Option<ReviewerRow>> {
    Ok(sqlx::query_as("SELECT principal.user_id,principal.id AS principal_id,account.email::text AS email FROM principals AS principal \
        JOIN department_members AS member ON member.company_id=principal.company_id AND member.root_user_id=principal.user_id \
        JOIN users AS account ON account.id=principal.user_id \
        JOIN companies AS company ON company.id=principal.company_id \
        JOIN workflow_runs AS run ON run.company_id=principal.company_id AND run.id=$3 \
        WHERE principal.company_id=$1 AND principal.id=$2 AND principal.kind='person' AND company.kind='production' \
          AND workflow_follow_reviewer_eligible($1,$3,$2) \
        ORDER BY principal.id LIMIT 1 FOR SHARE OF member, principal, account")
        .bind(scope.company.as_uuid()).bind(principal).bind(scope.run.as_uuid()).fetch_optional(db).await?)
}

#[derive(sqlx::FromRow)]
struct DecisionHead {
    run_id: Uuid,
    execution_id: Uuid,
}
#[derive(sqlx::FromRow)]
struct DecisionRow {
    learning_feedback_dropped: bool,
    reply_proposal_id: Option<Uuid>,
    subject_kind: String,
    choice: Option<String>,
    revision: i64,
    proposal_digest: String,
    submitted_by: Option<Uuid>,
    command_key: Option<String>,
    command_fingerprint: Option<String>,
}
#[derive(sqlx::FromRow)]
struct RunAssociation {
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    thread_id: Option<Uuid>,
}

/// Locks, in the documented order, everything a decision command reads, and rechecks current
/// authority. Missing, foreign or inaccessible records are a non-disclosing `NotFound`.
struct Locked {
    scope: ActivationRequest,
    run: waits::WaitRun,
    reviewer: authority::ReviewerAuthority,
}
#[derive(Clone, Copy)]
enum DecisionPurpose<'a> {
    Read,
    Comment,
    Submit(&'a SubmitDecision),
}

#[derive(PartialEq, Eq)]
enum DecisionAccounts {
    Viewer,
    Reply,
}

#[derive(sqlx::FromRow)]
struct SubmissionSource {
    subject_kind: String,
    submitted_at: Option<DateTime<Utc>>,
}

async fn account_purpose_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    purpose: DecisionPurpose<'_>,
) -> AppResult<DecisionAccounts> {
    let DecisionPurpose::Submit(command) = purpose else {
        return Ok(DecisionAccounts::Viewer);
    };
    let source: SubmissionSource = sqlx::query_as(
        "SELECT subject_kind,submitted_at FROM workflow_decisions \
         WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND id=$4",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(command.decision.0)
    .fetch_one(&mut *db)
    .await?;
    if source.submitted_at.is_some() || source.subject_kind != "business" {
        return Ok(DecisionAccounts::Viewer);
    }
    let run: waits::WaitRun = sqlx::query_as(
        "SELECT binding_id,state,deadline,max_steps FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).fetch_one(&mut *db).await?;
    let wait = decision_wait_on(db, scope, command.decision, DecisionWaitRead::Observe).await?;
    if !decision_is_open(&run, &wait, waits::now(db).await?)
        || channel_reply_completion::root_on(db, scope)
            .await?
            .is_none()
    {
        return Ok(DecisionAccounts::Viewer);
    }
    let binding = admission_binding::read_saved_binding(
        db,
        scope.company,
        WorkflowBindingId::new(run.binding_id),
        scope.run.as_uuid(),
    )
    .await?;
    let Some(activation) = activation::preview_on(db, scope).await? else {
        return Ok(DecisionAccounts::Viewer);
    };
    let completion = match prepare_submission(binding.bundle(), &activation, command) {
        Ok(completion) => completion,
        // Invalid submissions retain their ordinary validation after current reviewer authority.
        Err(AppError::BadRequest(_)) => return Ok(DecisionAccounts::Viewer),
        Err(error) => return Err(error),
    };
    let max_steps = u64::try_from(run.max_steps).map_err(|_| invalid())?;
    Ok(
        if activation.ordinal <= max_steps
            && channel_reply_completion::final_response_disposition(&completion)
                == Some(crate::domain::workflow::ResponseDisposition::Automatic)
        {
            DecisionAccounts::Reply
        } else {
            DecisionAccounts::Viewer
        },
    )
}

async fn lock_decision_typed(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    decision: DecisionId,
    purpose: DecisionPurpose<'_>,
) -> Result<Locked, DecisionSubmitFailure> {
    sqlx::query("SELECT set_config('lock_timeout','1000ms',true),set_config('statement_timeout','1000ms',true)")
        .execute(&mut **tx)
        .await
        .map_err(classify_submit_sqlx_error)?;
    let head: DecisionHead = sqlx::query_as(
        "SELECT run_id,execution_id FROM workflow_decisions WHERE company_id=$1 AND id=$2",
    )
    .bind(company.as_uuid())
    .bind(decision.0)
    .fetch_optional(&mut **tx)
    .await
    .map_err(classify_submit_sqlx_error)?
    .ok_or(DecisionSubmitFailure::Unauthorized)?;
    let job: Uuid = sqlx::query_scalar(
        "SELECT id FROM background_tasks WHERE company_id=$1 AND workflow_execution_id=$2 ",
    )
    .bind(company.as_uuid())
    .bind(head.execution_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(classify_submit_sqlx_error)?
    .ok_or(DecisionSubmitFailure::Unauthorized)?;
    let scope = ActivationRequest {
        company,
        run: RunId::new(head.run_id),
        execution: ExecutionId::new(head.execution_id),
        job: WorkflowJobId(job),
    };
    let accounts = account_purpose_on(tx, scope, purpose)
        .await
        .map_err(classify_submit_app_error)?;
    if matches!(accounts, DecisionAccounts::Reply) {
        action_authority::prelock_reply_on(
            tx,
            crate::application::workflow::actions::ActionScope {
                company,
                run: scope.run,
                execution: scope.execution,
            },
            Some(actor),
        )
        .await
        .map_err(classify_submit_app_error)?;
    } else {
        // Display, discussion and recorded replays depend only on the current viewer.
        // Historical actor/policy/reviewer mappings are not current authorization facts.
        let viewer: Option<Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE id=$1 FOR SHARE")
            .bind(actor.user_id())
            .fetch_optional(&mut **tx)
            .await
            .map_err(classify_submit_sqlx_error)?;
        viewer.ok_or(DecisionSubmitFailure::Unauthorized)?;
    }
    let reviewer = authority::authorize_reviewer_on(tx, company, actor)
        .await
        .map_err(classify_submit_app_error)?;
    // A concurrent settlement can reduce this to replay under the accounts already owned.
    // A newly applicable final effect requires a fresh transaction with its full account union.
    if account_purpose_on(tx, scope, purpose)
        .await
        .map_err(classify_submit_app_error)?
        != accounts
        && matches!(accounts, DecisionAccounts::Viewer)
    {
        return Err(DecisionSubmitFailure::RetryAccountPrelock);
    }
    // Run → execution → job, as `waits::lock`, but whatever the job's state: a settled
    // decision still answers reads and replays.
    let run: waits::WaitRun = sqlx::query_as("SELECT binding_id,state,deadline,max_steps FROM workflow_runs WHERE company_id=$1 AND id=$2 FOR UPDATE")
        .bind(company.as_uuid())
        .bind(head.run_id)
        .fetch_one(&mut **tx)
        .await
        .map_err(classify_submit_sqlx_error)?;
    authorize_run_association(tx, scope, actor, &reviewer)
        .await
        .map_err(classify_submit_app_error)?;
    sqlx::query(
        "SELECT id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND id=$3 FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(head.run_id)
    .bind(head.execution_id)
    .execute(&mut **tx)
    .await
    .map_err(classify_submit_sqlx_error)?;
    sqlx::query("SELECT id FROM background_tasks WHERE company_id=$1 AND id=$2 FOR UPDATE")
        .bind(company.as_uuid())
        .bind(job)
        .execute(&mut **tx)
        .await
        .map_err(classify_submit_sqlx_error)?;
    Ok(Locked {
        scope,
        run,
        reviewer,
    })
}

async fn lock_decision(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    decision: DecisionId,
    purpose: DecisionPurpose<'_>,
) -> AppResult<Locked> {
    lock_decision_typed(tx, company, actor, decision, purpose)
        .await
        .map_err(DecisionSubmitFailure::into_app_error)
}

async fn authorize_run_association(
    db: &mut PgConnection,
    scope: ActivationRequest,
    actor: WorkflowActor,
    reviewer: &authority::ReviewerAuthority,
) -> AppResult<()> {
    let association: RunAssociation = sqlx::query_as(
        "SELECT channel_id,principal_id,thread_id FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(&mut *db)
    .await?;
    let association = association::association_from_columns(association::AssociationColumns {
        channel_id: association.channel_id,
        principal_id: association.principal_id,
        thread_id: association.thread_id,
    })?;
    if association == RelatedAssociation::Company && !reviewer.privileged {
        return Err(missing());
    }
    association::authorize_association(db, scope.company, actor, association).await?;
    Ok(())
}

async fn submit_on(
    tx: &mut Transaction<'_, Postgres>,
    app_domain: Option<&str>,
    command: &SubmitDecision,
    notices: Option<&DecisionNotices>,
) -> AppResult<DecisionSubmission> {
    Box::pin(submit_on_typed(tx, app_domain, command, notices))
        .await
        .map_err(DecisionSubmitFailure::into_app_error)
}

/// Identical authorization, lock order, and state transition to [`submit_on`], returning a typed
/// [`DecisionSubmitFailure`] so interactive callbacks distinguish closed, stale, retryable,
/// unauthorized, and invalid-action outcomes without parsing error strings.
pub(crate) async fn submit_on_typed(
    tx: &mut Transaction<'_, Postgres>,
    app_domain: Option<&str>,
    command: &SubmitDecision,
    notices: Option<&DecisionNotices>,
) -> Result<DecisionSubmission, DecisionSubmitFailure> {
    let Locked {
        scope,
        run,
        reviewer,
    } = lock_decision_typed(
        tx,
        command.company,
        command.actor,
        command.decision,
        DecisionPurpose::Submit(command),
    )
    .await?;
    let wait = decision_wait(tx, scope, command.decision)
        .await
        .map_err(classify_submit_app_error)?;
    let row: DecisionRow = sqlx::query_as("SELECT reply_proposal_id,subject_kind,choice,revision,proposal_digest,submitted_by,command_key,command_fingerprint, EXISTS (SELECT 1 FROM learning_decision_capture_refusals AS refusal
        WHERE refusal.company_id=$1 AND refusal.decision_id=$2) AS learning_feedback_dropped FROM workflow_decisions WHERE company_id=$1 AND id=$2 FOR UPDATE")
        .bind(scope.company.as_uuid())
        .bind(command.decision.0)
        .fetch_one(&mut **tx)
        .await
        .map_err(classify_submit_sqlx_error)?;
    // Any listed member person may settle an `apply_blueprint`: each of its operations rechecks
    // the approver's own authority (plan 10 p05 D1.4). Other approvals need an owner or admin.
    if matches!(
        row.subject_kind.as_str(),
        "action_approval" | "token_allowance"
    ) && !reviewer.privileged
        && !(row.subject_kind == "action_approval"
            && approvals::approves_as_actor(
                &approvals::action_of(tx, scope, command.decision)
                    .await
                    .map_err(classify_submit_app_error)?,
            ))
    {
        return Err(DecisionSubmitFailure::Unauthorized);
    }
    let fingerprint = command.fingerprint().map_err(classify_submit_app_error)?;
    if row.submitted_by.is_some() {
        return if row.submitted_by == Some(reviewer.principal)
            && row.command_key.as_deref() == Some(command.command_key.as_str())
            && row.command_fingerprint.as_deref() == Some(fingerprint.as_str())
        {
            Ok(DecisionSubmission {
                learning_feedback_dropped: row.learning_feedback_dropped,
                disposition: DecisionDisposition::Replayed,
                revision: row.revision,
                successor: if row.subject_kind == "token_allowance"
                    || (row.subject_kind == "action_approval"
                        && row.choice.as_deref() == Some("approve"))
                {
                    None
                } else {
                    successor_of(tx, scope)
                        .await
                        .map_err(classify_submit_app_error)?
                },
            })
        } else {
            Err(DecisionSubmitFailure::Closed)
        };
    }
    let now = waits::now(tx).await.map_err(classify_submit_app_error)?;
    if !decision_is_open(&run, &wait, now) {
        return Err(DecisionSubmitFailure::Closed);
    }
    let listed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workflow_decision_reviewers WHERE company_id=$1 AND decision_id=$2 AND principal_id=$3)")
        .bind(scope.company.as_uuid())
        .bind(command.decision.0)
        .bind(reviewer.principal)
        .fetch_one(&mut **tx)
        .await
        .map_err(classify_submit_sqlx_error)?;
    if !listed {
        return Err(DecisionSubmitFailure::Unauthorized);
    }
    if row.reply_proposal_id.is_some() {
        channel_reply_approvals::require_clearance_on(tx, scope, command.actor.user_id())
            .await
            .map_err(classify_submit_app_error)?;
    }
    if command.expected_revision != row.revision || command.expected_artifact != row.proposal_digest
    {
        return Err(DecisionSubmitFailure::StalePrompt);
    }
    let normalized_teach = if let Some(teach) = &command.teach {
        let binding = admission_binding::read_saved_binding(
            tx,
            scope.company,
            WorkflowBindingId::new(run.binding_id),
            scope.run.as_uuid(),
        )
        .await
        .map_err(classify_submit_app_error)?;
        Some(
            validate_teach_against_bundle(teach, &command.feedback, binding.bundle())
                .map_err(classify_submit_app_error)?,
        )
    } else {
        None
    };
    let should_capture_signal = normalized_teach.is_some() || !command.feedback.trim().is_empty();
    let displayed_content = if should_capture_signal {
        Some(
            read::displayed_content_on(tx, scope, command.actor)
                .await
                .map_err(classify_submit_app_error)?,
        )
    } else {
        None
    };
    let mut submission = if row.subject_kind == "token_allowance" {
        tokens::submit(tx, scope, reviewer.principal, command, &fingerprint)
            .await
            .map_err(classify_submit_app_error)?
    } else if row.subject_kind == "action_approval" {
        approvals::submit(tx, scope, reviewer.principal, command, &fingerprint)
            .await
            .map_err(classify_submit_app_error)?
    } else {
        // Box the business completion phase; approvals never activate or complete this step.
        Box::pin(submit_business_on(
            tx,
            app_domain,
            scope,
            &run,
            reviewer.principal,
            command,
            &fingerprint,
            notices,
        ))
        .await
        .map_err(classify_submit_app_error)?
    };
    if submission.disposition == DecisionDisposition::Applied {
        // Feedback and teaching notes are visible to members who read decisions/learnings:
        // any link code pasted into them is dead across all three decision branches.
        let mut exposed = vec![command.feedback.as_str()];
        if let Some(teach) = &normalized_teach
            && !teach.note.is_empty()
        {
            exposed.push(teach.note.as_str());
        }
        crate::adapters::persistence::participant::burn_exposed_link_codes_on(
            tx,
            scope.company.as_uuid(),
            &exposed,
        )
        .await
        .map_err(classify_submit_app_error)?;
        if let Some(content) = displayed_content {
            let capture =
                capture_decision_signal_on(tx, scope, command, normalized_teach.as_ref(), content)
                    .await
                    .map_err(classify_submit_app_error)?;
            if capture == super::learning_signals::CaptureOutcome::DroppedCap {
                sqlx::query(
                    "INSERT INTO learning_decision_capture_refusals (company_id, decision_id) VALUES ($1, $2)",
                )
                    .bind(scope.company.as_uuid())
                    .bind(command.decision.0)
                    .execute(&mut **tx)
                    .await
                    .map_err(classify_submit_sqlx_error)?;
                submission.learning_feedback_dropped = true;
            }
        }
    }
    Ok(submission)
}

async fn capture_decision_signal_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActivationRequest,
    command: &SubmitDecision,
    teach: Option<&NormalizedTeachMark>,
    content: super::learning_signals::SignalCaptureContent,
) -> AppResult<super::learning_signals::CaptureOutcome> {
    use crate::entities::learning::{LearningSignalAuthor, LearningSignalKind};
    let author_name: Option<String> = sqlx::query_scalar(
        "SELECT COALESCE(NULLIF(btrim(username::text), ''), NULLIF(btrim(email::text), ''), 'Member') \
           FROM users WHERE id = $1",
    )
    .bind(command.actor.user_id())
    .fetch_optional(&mut **tx)
    .await?;
    let author = LearningSignalAuthor::user(
        command.actor.user_id(),
        author_name.unwrap_or_else(|| "Member".into()),
    );
    let feedback = command.feedback.trim();
    let input = match teach {
        Some(teach) => {
            let workflow_id = if teach.scope == TeachScope::Step {
                let id: Uuid = sqlx::query_scalar(
                    "SELECT workflow_id FROM workflow_runs WHERE company_id = $1 AND id = $2",
                )
                .bind(scope.company.as_uuid())
                .bind(scope.run.as_uuid())
                .fetch_one(&mut **tx)
                .await?;
                Some(WorkflowId::new(id))
            } else {
                None
            };
            let text = match (teach.note.is_empty(), feedback.is_empty()) {
                (false, false) => format!("{}\n\n{feedback}", teach.note),
                (false, true) => teach.note.clone(),
                (true, false) => feedback.to_owned(),
                (true, true) => format!(
                    "Corrected label: {}",
                    teach.expected_label.as_deref().unwrap_or_default()
                ),
            };
            super::learning_signals::SignalCaptureInput {
                company: scope.company,
                run: scope.run,
                workflow_id,
                step_key: teach.step_key.clone(),
                kind: LearningSignalKind::Teach,
                decision_id: Some(command.decision.0),
                text,
                reason: None,
                scope_hint: Some(teach.scope.as_hint()),
                expected_label: teach.expected_label.clone(),
                author,
                content,
            }
        }
        None => super::learning_signals::SignalCaptureInput {
            company: scope.company,
            run: scope.run,
            workflow_id: None,
            step_key: None,
            kind: LearningSignalKind::DecisionFeedback,
            decision_id: Some(command.decision.0),
            text: feedback.to_owned(),
            reason: None,
            scope_hint: None,
            expected_label: None,
            author,
            content,
        },
    };
    super::learning_signals::capture_signal_on(tx, input).await
}

fn restore_learning_sources(proposal: &Value, data: &mut Value) -> AppResult<()> {
    for item in data
        .get_mut("items")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let Some(row) = item.as_object_mut() else {
            continue;
        };
        let Some(index) = row.remove("proposal_index") else {
            continue;
        };
        let original = index
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| proposal["items"].get(index))
            .ok_or_else(|| AppError::BadRequest("Learning proposal item is unavailable.".into()))?;
        for field in ["op", "kind", "target"] {
            if row.get(field).unwrap_or(&Value::Null) != &original[field] {
                return Err(AppError::BadRequest(
                    "Learning proposal item changed.".into(),
                ));
            }
        }
        let sources = original["sources"].as_array().cloned().unwrap_or_default();
        row.insert("sources".to_owned(), Value::Array(sources));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn submit_business_on(
    tx: &mut Transaction<'_, Postgres>,
    app_domain: Option<&str>,
    scope: ActivationRequest,
    run: &waits::WaitRun,
    principal: Uuid,
    command: &SubmitDecision,
    fingerprint: &str,
    notices: Option<&DecisionNotices>,
) -> AppResult<DecisionSubmission> {
    let binding = admission_binding::read_saved_binding(
        tx,
        scope.company,
        WorkflowBindingId::new(run.binding_id),
        scope.run.as_uuid(),
    )
    .await?;
    let activation = activation::activate_on(tx, scope)
        .await?
        .ok_or_else(invalid)?;
    // Invalid choice, data or feedback: `BadRequest`, the transaction rolls back and the
    // decision stays open (R5).
    let learning_review: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_follow_decisions
          WHERE company_id=$1 AND decision_id=$2 AND selection->>'learning_managers'='true')",
    )
    .bind(scope.company.as_uuid())
    .bind(command.decision.0)
    .fetch_one(&mut **tx)
    .await?;
    let mut resolved;
    let command = if learning_review {
        resolved = command.clone();
        restore_learning_sources(&activation.inputs["proposal"], &mut resolved.data)?;
        &resolved
    } else {
        command
    };
    let completion = prepare_submission(binding.bundle(), &activation, command)?;
    if learning_review {
        let eligible: bool = sqlx::query_scalar(
            "SELECT $4 = ANY(workflow_learning_review_managers($1, $2, $3))
                    AND workflow_learning_review_items_allowed($1, member.principal_id, member.role, member.content_access_level::smallint, $6)
               FROM membership_of($5, $1) AS member",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(command.decision.0)
        .bind(principal)
        .bind(command.actor.user_id())
        .bind(&command.data)
        .fetch_optional(&mut **tx)
        .await?
        .unwrap_or(false);
        if !eligible {
            return Err(missing());
        }
    }
    sqlx::query("UPDATE workflow_decisions SET submitted_at=clock_timestamp(),submitted_by=$3,command_key=$4,command_fingerprint=$5,choice=$6,feedback=$7,data=$8,revision=revision+1 WHERE company_id=$1 AND id=$2 AND submitted_at IS NULL")
        .bind(scope.company.as_uuid()).bind(command.decision.0).bind(principal).bind(command.command_key.as_str()).bind(fingerprint).bind(&command.choice).bind(&command.feedback).bind(&command.data).execute(&mut **tx).await?;
    let revision = command.expected_revision + 1;
    follow_reviewers::withdraw_on(tx, scope.company, command.decision.0, &[]).await?;
    waits::audit(tx, scope, "decision_submitted").await?;
    let successor = complete_business_on(
        tx,
        app_domain,
        scope,
        run,
        &binding,
        &activation,
        &completion,
        notices,
    )
    .await?;
    if learning_review && matches!(successor, batch_commit::CompletionProgress::Advanced(_)) {
        learning_steps::declines::record_on(
            tx,
            scope,
            &command.choice,
            &command.data,
            activation.inputs.get("proposal"),
        )
        .await?;
    }
    let successor = match successor {
        batch_commit::CompletionProgress::Advanced(next) => next,
        batch_commit::CompletionProgress::Parked => None,
        batch_commit::CompletionProgress::Refused => successor_of(tx, scope).await?,
    };
    Ok(DecisionSubmission {
        learning_feedback_dropped: false,
        disposition: DecisionDisposition::Applied,
        revision,
        successor,
    })
}

async fn complete_business_on(
    tx: &mut Transaction<'_, Postgres>,
    app_domain: Option<&str>,
    scope: ActivationRequest,
    run: &waits::WaitRun,
    binding: &ConfiguredBinding,
    activation: &ActivatedExecution,
    completion: &crate::application::workflow::batch::PureCompletion,
    notices: Option<&DecisionNotices>,
) -> AppResult<batch_commit::CompletionProgress> {
    let max_steps = u64::try_from(run.max_steps).map_err(|_| invalid())?;
    if activation.ordinal > max_steps
        || (activation.ordinal >= max_steps
            && matches!(completion.target, TransitionTarget::Step(_)))
    {
        wait_commit::fail(tx, scope, WaitFailureReason::ActivationLimit).await?;
        return Ok(batch_commit::CompletionProgress::Advanced(None));
    }
    let source_wait: Uuid = sqlx::query_scalar("UPDATE workflow_waits SET state='completed',settled_at=clock_timestamp() WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND state='waiting' RETURNING id")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).fetch_one(&mut **tx).await?;
    sqlx::query("UPDATE workflow_runs SET state='running',waiting_reason=NULL WHERE company_id=$1 AND id=$2")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).execute(&mut **tx).await?;
    Box::pin(batch_commit::complete(
        tx,
        app_domain,
        scope,
        batch_commit::CompletedStep {
            activated: activation,
            graph: binding.bundle().compiled().graph(),
        },
        completion,
        run.max_steps,
        completion_job::CompletionOwner::Parked(WaitId::new(source_wait)),
        notices,
    ))
    .await
}

#[path = "sandbox_decision.rs"]
mod sandbox_decision;

pub(super) use sandbox_decision::reviewer_on as sandbox_reviewer_on;

async fn successor_of(
    db: &mut PgConnection,
    scope: ActivationRequest,
) -> AppResult<Option<ActivationRequest>> {
    let next: Option<Option<Uuid>> = sqlx::query_scalar("SELECT successor_execution_id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 AND id=$3")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid()).fetch_optional(&mut *db).await?;
    let Some(Some(next)) = next else {
        return Ok(None);
    };
    let job: Uuid = sqlx::query_scalar(
        "SELECT id FROM background_tasks WHERE company_id=$1 AND workflow_execution_id=$2 ",
    )
    .bind(scope.company.as_uuid())
    .bind(next)
    .fetch_one(db)
    .await?;
    Ok(Some(ActivationRequest {
        execution: ExecutionId::new(next),
        job: WorkflowJobId(job),
        ..scope
    }))
}

async fn comment_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &AddDecisionComment,
) -> AppResult<DecisionComment> {
    let Locked {
        scope, reviewer, ..
    } = lock_decision(
        tx,
        command.company,
        command.actor,
        command.decision,
        DecisionPurpose::Comment,
    )
    .await?;
    let saved: Option<(i64, String)> = sqlx::query_as("SELECT sequence,body FROM workflow_decision_comments WHERE company_id=$1 AND decision_id=$2 AND author_principal_id=$3 AND command_key=$4")
        .bind(scope.company.as_uuid()).bind(command.decision.0).bind(reviewer.principal).bind(command.command_key.as_str()).fetch_optional(&mut **tx).await?;
    if let Some((sequence, body)) = saved {
        return if body == command.body {
            Ok(DecisionComment {
                disposition: DecisionDisposition::Replayed,
                sequence,
            })
        } else {
            Err(AppError::Conflict(
                "Workflow decision comment key was reused".into(),
            ))
        };
    }
    let wait = decision_wait(tx, scope, command.decision).await?;
    if wait.state != "waiting" {
        return Err(closed());
    }
    let last: i64 = sqlx::query_scalar("SELECT COALESCE(MAX(sequence),0) FROM workflow_decision_comments WHERE company_id=$1 AND decision_id=$2")
        .bind(scope.company.as_uuid()).bind(command.decision.0).fetch_one(&mut **tx).await?;
    if last >= MAX_DECISION_COMMENTS {
        return Err(AppError::Conflict(
            "Workflow decision comment limit reached".into(),
        ));
    }
    crate::adapters::persistence::participant::burn_exposed_link_codes_on(
        tx,
        scope.company.as_uuid(),
        &[&command.body],
    )
    .await?;
    sqlx::query("INSERT INTO workflow_decision_comments(company_id,decision_id,sequence,author_principal_id,command_key,body) VALUES($1,$2,$3,$4,$5,$6)")
        .bind(scope.company.as_uuid()).bind(command.decision.0).bind(last + 1).bind(reviewer.principal).bind(command.command_key.as_str()).bind(&command.body).execute(&mut **tx).await?;
    Ok(DecisionComment {
        disposition: DecisionDisposition::Applied,
        sequence: last + 1,
    })
}

mod read;
use read::read_on;

#[path = "decision_approvals.rs"]
pub(super) mod approvals;

fn decision_is_open(run: &waits::WaitRun, wait: &waits::WaitRow, now: DateTime<Utc>) -> bool {
    wait.reason == "decision"
        && wait.state == "waiting"
        && run.state == "waiting"
        && wait.deadline > now
        && run.deadline > now
}

enum DecisionWaitRead {
    Observe,
    Lock,
}

fn decision_wait(
    db: &mut PgConnection,
    scope: ActivationRequest,
    decision: DecisionId,
) -> impl std::future::Future<Output = AppResult<waits::WaitRow>> + '_ {
    decision_wait_on(db, scope, decision, DecisionWaitRead::Lock)
}

async fn decision_wait_on(
    db: &mut PgConnection,
    scope: ActivationRequest,
    decision: DecisionId,
    purpose: DecisionWaitRead,
) -> AppResult<waits::WaitRow> {
    const SELECT: &str = "SELECT wait.id,wait.deadline,wait.reason,wait.state,wait.event_name,wait.correlation,wait.failure_code FROM workflow_decisions AS decision JOIN workflow_waits AS wait ON wait.company_id=decision.company_id AND wait.id=decision.wait_id WHERE decision.company_id=$1 AND decision.run_id=$2 AND decision.execution_id=$3 AND decision.id=$4";
    let query = match purpose {
        DecisionWaitRead::Observe => SELECT.to_owned(),
        DecisionWaitRead::Lock => format!("{SELECT} FOR UPDATE OF wait"),
    };
    sqlx::query_as(&query)
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .bind(decision.0)
        .fetch_optional(db)
        .await?
        .ok_or_else(missing)
}

#[path = "decision_tokens.rs"]
pub(super) mod tokens;

#[cfg(test)]
#[path = "decision_card_audience_tests.rs"]
mod card_audience_tests;
