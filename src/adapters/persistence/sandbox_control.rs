//! Own the controller, stand-in and exact command under the sandbox lock hierarchy.
use super::PostgresPersistence;
use crate::{
    app_error::{AppError, AppResult},
    application::{
        ports::thread::qualified_email_identity,
        workflow::{IdempotencyKey, sandbox_control::*},
    },
    domain::workflow::CompanyId,
    entities::{access_level::AccessLevel, transport::QualifiedIdentity},
};
use async_trait::async_trait;
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

fn denied() -> AppError {
    AppError::NotFound("Eligible sandbox operation not found".into())
}

#[derive(Clone, Copy)]
pub(in crate::adapters::persistence) enum Controller {
    Operator(Uuid),
    Eval(Uuid),
}
impl Controller {
    pub(in crate::adapters::persistence) fn from_command(
        controller: SandboxController<'_>,
        company: CompanyId,
    ) -> AppResult<Self> {
        match controller {
            SandboxController::Operator(actor) => Ok(Self::Operator(actor.user_id())),
            SandboxController::Attempt(capability) if capability.attempt() == company => {
                Ok(Self::Eval(capability.eval_run()))
            }
            _ => Err(denied()),
        }
    }

    pub(in crate::adapters::persistence) fn columns(self) -> (Option<Uuid>, Option<Uuid>) {
        match self {
            Self::Operator(user) => (Some(user), None),
            Self::Eval(run) => (None, Some(run)),
        }
    }
}

pub(in crate::adapters::persistence) async fn lock_controller_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    controller: Controller,
) -> AppResult<Uuid> {
    if let Controller::Operator(user) = controller {
        let account: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM users WHERE id=$1 FOR SHARE")
                .bind(user)
                .fetch_optional(&mut **tx)
                .await?;
        account.ok_or_else(denied)?;
    }
    let source: Uuid =
        sqlx::query_scalar("SELECT source_company_id FROM sandbox_companies WHERE company_id=$1")
            .bind(company.as_uuid())
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(denied)?;
    super::company::sandbox::lock_source(tx, source).await?;
    sqlx::query("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
        .bind(company.as_uuid())
        .execute(&mut **tx)
        .await?;
    let (operator, eval) = controller.columns();
    let allowed: bool = sqlx::query_scalar(
        "SELECT CASE WHEN sandbox.kind='eval_sandbox' AND $2::uuid IS NOT NULL
                     THEN EXISTS (SELECT 1 FROM public.membership_of($2,sandbox.company_id))
                     WHEN sandbox.kind='eval_attempt' AND $3::uuid IS NOT NULL
                     THEN sandbox.locked_by_eval_run_id=$3 ELSE false END IS TRUE
           FROM sandbox_companies AS sandbox
          WHERE sandbox.company_id=$1 AND sandbox.status='ready'
            AND sandbox.expires_at>clock_timestamp() FOR SHARE",
    )
    .bind(company.as_uuid())
    .bind(operator)
    .bind(eval)
    .fetch_optional(&mut **tx)
    .await?
    .unwrap_or(false);
    if !allowed {
        return Err(denied());
    }
    Ok(source)
}

pub(in crate::adapters::persistence) async fn require_controller_level_on(
    db: &mut PgConnection,
    company: CompanyId,
    controller: Controller,
    content: AccessLevel,
) -> AppResult<()> {
    let level: i16 = match controller {
        Controller::Operator(user) => {
            sqlx::query_scalar("SELECT content_access_level::smallint FROM membership_of($1,$2)")
                .bind(user)
                .bind(company.as_uuid())
                .fetch_optional(db)
                .await?
                .ok_or_else(denied)?
        }
        Controller::Eval(_) => sqlx::query_scalar(
            "SELECT access_level_ceiling::smallint FROM sandbox_companies WHERE company_id=$1",
        )
        .bind(company.as_uuid())
        .fetch_optional(db)
        .await?
        .ok_or_else(denied)?,
    };
    let limit = AccessLevel::try_from(level).map_err(|_| denied())?;
    if content > limit {
        return Err(AppError::RequestAboveLevel { content, limit });
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct CommandRow {
    id: Uuid,
    operator_user_id: Option<Uuid>,
    eval_run_id: Option<Uuid>,
    author_principal_id: Uuid,
    author_membership_id: Uuid,
    target_channel_id: Option<Uuid>,
    target_principal_id: Option<Uuid>,
    target_thread_id: Option<Uuid>,
    target_reply_message_id: Option<Uuid>,
    target_reply_run_id: Option<Uuid>,
    target_wait_id: Option<Uuid>,
    content_level: i16,
    fingerprint: Vec<u8>,
}

impl CommandRow {
    fn controller(&self) -> AppResult<Controller> {
        match (self.operator_user_id, self.eval_run_id) {
            (Some(user), None) => Ok(Controller::Operator(user)),
            (None, Some(run)) => Ok(Controller::Eval(run)),
            _ => Err(denied()),
        }
    }
}

const COMMAND_COLUMNS: &str =
    "id,operator_user_id,eval_run_id,author_principal_id,author_membership_id,
     target_channel_id,target_principal_id,target_thread_id,target_reply_message_id,target_reply_run_id,target_wait_id,content_level::smallint,fingerprint";

#[async_trait]
impl SandboxInjectionStore for PostgresPersistence {
    async fn reserve_injection(
        &self,
        controller: SandboxController<'_>,
        command: &SandboxInject,
    ) -> AppResult<(SandboxIngressProof, QualifiedIdentity)> {
        let controller = Controller::from_command(controller, command.company)?;
        let mut tx = self.pool().begin().await?;
        let source = lock_controller_on(&mut tx, command.company, controller).await?;
        require_controller_level_on(&mut tx, command.company, controller, command.content_level)
            .await?;
        let company = command.company.as_uuid();
        let author = command.author.as_uuid();
        let channel = command.target.desk_id();
        let principal = command.target.principal_id().map(|value| value.as_uuid());
        let (incarnation, address) = author_on(
            &mut tx,
            company,
            author,
            channel,
            principal,
            command.target_thread_id,
            command.content_level,
        )
        .await?;
        let payload = json!({
            "version": 1,
            "author": command.author,
            "channel": channel,
            "principal": principal,
            "thread": command.target_thread_id,
            "reply_to": command.reply_to,
            "subject": command.subject,
            "body": command.body,
            "level": command.content_level,
            "mentions": command.mentions,
        });
        let fingerprint = Sha256::digest(serde_json::to_vec(&payload).map_err(|_| denied())?);
        let (operator, eval) = controller.columns();
        let reply = command.reply_to.map(|message| message.as_uuid());
        let kind = if reply.is_some() { "reply" } else { "inject" };
        let existing: Option<CommandRow> = sqlx::query_as(&format!(
            "SELECT {COMMAND_COLUMNS} FROM sandbox_control_receipts
              WHERE company_id=$1 AND kind=$2 AND logical_key=$3",
        ))
        .bind(company)
        .bind(kind)
        .bind(command.key.as_str())
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(row) = existing {
            if row.controller()?.columns() != (operator, eval)
                || row.author_membership_id != incarnation
                || row.fingerprint != fingerprint.as_slice()
            {
                return Err(AppError::Conflict(
                    "Sandbox command key already names different work".into(),
                ));
            }
            return Ok((
                SandboxIngressProof::reserved(
                    command.company,
                    row.id,
                    command.author,
                    command.content_level,
                ),
                qualified_email_identity(address)?,
            ));
        }
        let (wait, reply_run) = match reply {
            Some(message) => {
                let thread = command.target_thread_id.ok_or_else(denied)?;
                let (wait, run, floor) =
                    owed_reply_on(&mut tx, company, author, thread, message).await?;
                require_controller_level_on(&mut tx, command.company, controller, floor).await?;
                (Some(wait), Some(run))
            }
            None => (None, None),
        };
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO sandbox_control_receipts
                  (company_id,source_company_id,logical_key,kind,operator_user_id,eval_run_id,
                   author_principal_id,author_membership_id,target_channel_id,target_principal_id,
                   target_thread_id,content_level,fingerprint,target_reply_message_id,target_reply_run_id,target_wait_id)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12::smallint,$13,$14,$15,$16)
             RETURNING id",
        ).bind(company).bind(source).bind(command.key.as_str()).bind(kind).bind(operator).bind(eval)
            .bind(author).bind(incarnation).bind(channel).bind(principal).bind(command.target_thread_id)
            .bind(command.content_level.as_i16()).bind(fingerprint.as_slice()).bind(reply)
            .bind(reply_run).bind(wait).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok((
            SandboxIngressProof::reserved(
                command.company,
                id,
                command.author,
                command.content_level,
            ),
            qualified_email_identity(address)?,
        ))
    }
}

async fn author_on(
    db: &mut PgConnection,
    company: Uuid,
    author: Uuid,
    channel: Option<Uuid>,
    target: Option<Uuid>,
    thread: Option<Uuid>,
    level: AccessLevel,
) -> AppResult<(Uuid, String)> {
    sqlx::query_as(
        "SELECT member.id,seat.address::text
           FROM sandbox_standins AS seat
           JOIN sandbox_companies AS sandbox ON sandbox.company_id=seat.company_id
           JOIN departments AS root ON root.company_id=seat.company_id AND root.is_root
           JOIN department_members AS member ON member.company_id=seat.company_id
              AND member.department_id=root.id AND member.principal_id=seat.principal_id
           LEFT JOIN channels AS desk ON desk.company_id=seat.company_id AND desk.id=$3
          WHERE seat.company_id=$1 AND seat.principal_id=$2
            AND member.access_level IS NOT NULL
            AND $6::smallint <= LEAST(member.access_level,sandbox.access_level_ceiling)
            AND num_nonnulls($3::uuid,$4::uuid)=1
            AND ($3::uuid IS NULL OR (desk.enabled AND
                 (desk.access_mode='public' OR EXISTS (
                    SELECT 1 FROM channel_principal_grants AS access_grant
                     WHERE access_grant.company_id=seat.company_id AND access_grant.channel_id=desk.id
                       AND access_grant.principal_id=seat.principal_id AND access_grant.capability='participate'))))
            AND (desk.kind IS DISTINCT FROM 'room' OR EXISTS (
                  SELECT 1 FROM room_members AS roster
                   WHERE roster.company_id=seat.company_id AND roster.channel_id=desk.id
                     AND roster.principal_id=seat.principal_id AND roster.root_membership_id=member.id
                     AND roster.member_kind='standin'))
            AND ($4::uuid IS NULL OR EXISTS (SELECT 1 FROM principals WHERE company_id=seat.company_id
                                                            AND id=$4 AND kind='agent'))
            AND ($5::uuid IS NULL OR EXISTS (
                  SELECT 1 FROM threads WHERE company_id=seat.company_id AND id=$5
                   AND channel_id IS NOT DISTINCT FROM $3::uuid AND principal_id IS NOT DISTINCT FROM $4::uuid))
            FOR SHARE OF member",
    ).bind(company).bind(author).bind(channel).bind(target).bind(thread).bind(level.as_i16())
        .fetch_optional(db).await?.ok_or_else(denied)
}

pub(super) async fn lock_injection_on(
    tx: &mut Transaction<'_, Postgres>,
    proof: SandboxIngressProof,
    request: &crate::transport::InboundCommitRequest,
) -> AppResult<()> {
    let company = proof.company().as_uuid();
    if company != request.company_id
        || !request.deliveries.is_empty()
        || request.reply_delivery != crate::transport::ReplyDelivery::InAppOnly
    {
        return Err(denied());
    }
    let [association] = &*request.associations else {
        return Err(denied());
    };
    let row: CommandRow = sqlx::query_as(&format!(
        "SELECT {COMMAND_COLUMNS} FROM sandbox_control_receipts
          WHERE company_id=$1 AND id=$2 AND kind IN ('inject','reply')",
    ))
    .bind(company)
    .bind(proof.receipt())
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(denied)?;
    let controller = row.controller()?;
    lock_controller_on(tx, proof.company(), controller).await?;
    require_controller_level_on(tx, proof.company(), controller, proof.level()).await?;
    if let Some(run) = row.target_reply_run_id {
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('workflow_wait_events:' || $1::text || ':' || $2::text,0))")
            .bind(company).bind(run).execute(&mut **tx).await?;
        sqlx::query("SELECT id FROM workflow_runs WHERE company_id=$1 AND id=$2 FOR KEY SHARE")
            .bind(company)
            .bind(run)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(denied)?;
        let stored: Option<Uuid> = sqlx::query_scalar(
            "SELECT result_message_id FROM sandbox_control_receipts WHERE company_id=$1 AND id=$2",
        )
        .bind(company)
        .bind(proof.receipt())
        .fetch_one(&mut **tx)
        .await?;
        if stored.is_none() {
            let (wait, current, floor) = owed_reply_on(
                tx,
                company,
                row.author_principal_id,
                row.target_thread_id.ok_or_else(denied)?,
                row.target_reply_message_id.ok_or_else(denied)?,
            )
            .await?;
            require_controller_level_on(tx, proof.company(), controller, floor).await?;
            if row.target_wait_id != Some(wait) || run != current {
                return Err(denied());
            }
        }
    }
    let (id, _) = author_on(
        tx,
        company,
        row.author_principal_id,
        row.target_channel_id,
        row.target_principal_id,
        row.target_thread_id,
        proof.level(),
    )
    .await?;
    if row.target_thread_id.is_some_and(|thread| {
        association.target != crate::transport::ThreadTarget::Existing(thread)
    }) || row.target_reply_message_id
        != request
            .envelope
            .directives
            .reply_to_message_id
            .map(|message| message.as_uuid())
    {
        return Err(denied());
    }
    if row.author_principal_id != proof.author().as_uuid()
        || row.content_level != proof.level().as_i16()
        || row.author_membership_id != id
        || row.target_channel_id != association.address_target.desk_id()
        || row.target_principal_id
            != association
                .address_target
                .principal_id()
                .map(|value| value.as_uuid())
    {
        return Err(denied());
    }
    Ok(())
}

#[async_trait]
impl SandboxScheduleStore for PostgresPersistence {
    async fn reserve_schedule_fire(
        &self,
        controller: SandboxController<'_>,
        command: &SandboxScheduleFire,
    ) -> AppResult<Uuid> {
        let controller = match controller {
            SandboxController::Operator(actor) => Controller::Operator(actor.user_id()),
            SandboxController::Attempt(capability) if capability.attempt() == command.company => {
                Controller::Eval(capability.eval_run())
            }
            _ => return Err(denied()),
        };
        let mut tx = self.pool().begin().await?;
        let source = lock_controller_on(&mut tx, command.company, controller).await?;
        let company = command.company.as_uuid();
        let (operator, eval) = controller.columns();
        let previous: Option<(Uuid, Option<Uuid>, Option<Uuid>, Option<Uuid>, Option<Uuid>)> =
            sqlx::query_as(
                "SELECT receipt.id,receipt.operator_user_id,receipt.eval_run_id,
                        receipt.target_schedule_id,occurrence.id
                   FROM sandbox_control_receipts AS receipt
                   LEFT JOIN schedule_runs AS occurrence ON occurrence.company_id=receipt.company_id
                        AND occurrence.sandbox_control_id=receipt.id
                  WHERE receipt.company_id=$1 AND receipt.logical_key=$2",
            )
            .bind(company)
            .bind(command.key.as_str())
            .fetch_optional(&mut *tx)
            .await?;
        if let Some((_, saved_operator, saved_eval, schedule, occurrence)) = previous {
            if (saved_operator, saved_eval, schedule) == (operator, eval, Some(command.schedule))
                && let Some(id) = occurrence
            {
                return Ok(id);
            }
            return Err(AppError::Conflict(
                "Sandbox command key already names different work".into(),
            ));
        }
        let (channel, binding, revision, standin, incarnation): (Uuid, Uuid, i64, Uuid, Uuid) =
            sqlx::query_as(
                "SELECT schedule.channel_id,schedule.binding_id,config.revision,
                    config.run_as_standin_principal_id,config.run_as_standin_membership_id
               FROM channel_schedules AS schedule
               JOIN workflow_bindings AS binding ON binding.company_id=schedule.company_id
                AND binding.id=schedule.binding_id
               JOIN workflow_binding_revisions AS config ON config.company_id=binding.company_id
                AND config.binding_id=binding.id AND config.revision=binding.configuration_revision
              WHERE schedule.company_id=$1 AND schedule.id=$2 AND binding.active
                AND config.run_as_standin_principal_id IS NOT NULL FOR SHARE OF schedule,binding",
            )
            .bind(company)
            .bind(command.schedule)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(denied)?;
        let actual = super::workflow::check_sandbox_binding_seat_on(
            &mut tx,
            command.company,
            crate::entities::transport::PrincipalId::new(standin),
            crate::application::workflow::RelatedAssociation::Channel(
                crate::application::workflow::RelatedChannelId::new(channel),
            ),
        )
        .await?;
        if actual.0 != incarnation {
            return Err(denied());
        }
        let fingerprint = Sha256::digest(command.schedule.as_bytes());
        let receipt: Uuid = sqlx::query_scalar(
            "INSERT INTO sandbox_control_receipts
                   (company_id,source_company_id,logical_key,kind,operator_user_id,eval_run_id,
                    author_principal_id,author_membership_id,target_channel_id,content_level,fingerprint,
                    target_schedule_id,target_binding_id,target_binding_revision)
             VALUES ($1,$2,$3,'fire_schedule',$4,$5,$6,$7,$8,0,$9,$10,$11,$12) RETURNING id",
        ).bind(company).bind(source).bind(command.key.as_str()).bind(operator).bind(eval)
            .bind(standin).bind(incarnation).bind(channel).bind(fingerprint.as_slice())
            .bind(command.schedule).bind(binding).bind(revision).fetch_one(&mut *tx).await?;
        let occurrence: Uuid = sqlx::query_scalar(
            "INSERT INTO schedule_runs
                  (id,schedule_id,scheduled_for,company_id,channel_id,binding_id,
                   command_key,sandbox_control_id)
             VALUES (gen_random_uuid(),$1,clock_timestamp(),$2,$3,$4,$5,$6) RETURNING id",
        )
        .bind(command.schedule)
        .bind(company)
        .bind(channel)
        .bind(binding)
        .bind(format!("sandbox:{receipt}"))
        .bind(receipt)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(occurrence)
    }
}

const OWED_REPLY_SQL: &str =
        "SELECT wait.id AS wait_id,run.id AS run_id,GREATEST(run.content_level,question_message.access_level)::smallint AS floor
           FROM workflow_message_destinations AS destination
           JOIN workflow_runs AS run ON run.company_id=destination.company_id AND run.id=destination.run_id
           JOIN thread_messages AS filed ON filed.company_id=destination.company_id
              AND filed.message_id=destination.message_id AND filed.thread_id=destination.thread_id
           JOIN messages AS question_message ON question_message.company_id=destination.company_id
              AND question_message.id=destination.message_id
           JOIN departments AS root ON root.company_id=destination.company_id AND root.is_root
           JOIN department_members AS author_member ON author_member.company_id=root.company_id
              AND author_member.department_id=root.id AND author_member.principal_id=author.principal_id
           JOIN workflow_waits AS wait ON wait.company_id=run.company_id AND wait.run_id=run.id
              AND wait.correlation=destination.message_id::text AND wait.reason='event'
           LEFT JOIN workflow_channel_questions AS question ON question.company_id=destination.company_id
              AND question.message_id=destination.message_id
          WHERE destination.company_id=$1 AND destination.thread_id=$2 AND destination.message_id=$3
            AND run.state='waiting' AND run.deadline>clock_timestamp() AND run.origin_sandbox_control_id IS NOT NULL
            AND wait.state='waiting' AND wait.deadline>clock_timestamp()
            AND author_member.access_level>=GREATEST(run.content_level,question_message.access_level)
            AND ((wait.event_name='channel.question.reply' AND question.wait_id=wait.id AND question.respondent_id=author.principal_id)
                 OR (wait.event_name='message.reply' AND (
                    destination.kind='user' AND destination.principal_id=author.principal_id
                    OR destination.kind='reply' AND EXISTS (SELECT 1 FROM messages AS source
                         WHERE source.company_id=destination.company_id AND source.id=destination.replied_message_id
                           AND source.author_principal_id=author.principal_id)
                    OR destination.kind='channel')))
            AND NOT EXISTS (
                 SELECT 1 FROM workflow_wait_events AS answer WHERE answer.company_id=wait.company_id
                  AND answer.run_id=wait.run_id AND answer.event_name=wait.event_name
                  AND answer.correlation=wait.correlation)
          FOR KEY SHARE OF run,wait";

async fn owed_reply_on(
    db: &mut PgConnection,
    company: Uuid,
    author: Uuid,
    thread: Uuid,
    answer: Uuid,
) -> AppResult<(Uuid, Uuid, AccessLevel)> {
    let (wait, run, floor): (Uuid, Uuid, i16) = sqlx::query_as(&format!(
        "SELECT owed.wait_id,owed.run_id,owed.floor FROM (VALUES ($4::uuid)) AS author(principal_id)
         CROSS JOIN LATERAL ({OWED_REPLY_SQL}) AS owed",
    ))
    .bind(company)
    .bind(thread)
    .bind(answer)
    .bind(author)
    .fetch_optional(db)
    .await?
    .ok_or_else(denied)?;
    Ok((wait, run, floor.try_into().map_err(|_| denied())?))
}

impl PostgresPersistence {
    /// Choices for an already-authorized source-message page. The reply command rechecks all
    /// underlying authority, exact correlation and content limits in its own transactions.
    pub(crate) async fn sandbox_reply_choices(
        &self,
        company: CompanyId,
        viewer: Uuid,
        target: crate::entities::address::AddressTarget,
        thread: Uuid,
        message: Uuid,
    ) -> AppResult<Vec<(Uuid, String)>> {
        let mut tx = self.pool().begin().await?;
        lock_controller_on(&mut tx, company, Controller::Operator(viewer)).await?;
        let choices: Vec<(Uuid, String)> = sqlx::query_as(&format!(
            "SELECT DISTINCT author.principal_id,person.display_label
               FROM sandbox_standins AS author
               JOIN principals AS person ON person.company_id=author.company_id AND person.id=author.principal_id
               CROSS JOIN LATERAL ({OWED_REPLY_SQL}) AS owed
              WHERE author.company_id=$1 AND EXISTS (SELECT 1 FROM membership_of($4,$1)
                WHERE content_access_level>=owed.floor) ORDER BY person.display_label,author.principal_id",
        )).bind(company.as_uuid()).bind(thread).bind(message).bind(viewer)
            .fetch_all(&mut *tx).await?;
        let mut eligible = Vec::new();
        for (seat, label) in choices {
            match author_on(
                &mut tx,
                company.as_uuid(),
                seat,
                target.desk_id(),
                target.principal_id().map(|value| value.as_uuid()),
                Some(thread),
                AccessLevel::PUBLIC,
            )
            .await
            {
                Ok(_) => eligible.push((seat, label)),
                Err(AppError::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
        }
        tx.commit().await?;
        Ok(eligible)
    }
}

pub(super) async fn settle_reply_on(
    tx: &mut Transaction<'_, Postgres>,
    proof: SandboxIngressProof,
    message: crate::entities::message::CanonicalMessageId,
    intent: Uuid,
    thread: Uuid,
    answer: crate::entities::message::CanonicalMessageId,
) -> AppResult<()> {
    use crate::application::workflow::waits::{IngressReply, ReplyIngress, WorkflowEventId};
    let company = proof.company();
    let run: Uuid = sqlx::query_scalar(
        "SELECT target_reply_run_id FROM sandbox_control_receipts
          WHERE company_id=$1 AND id=$2 AND kind='reply' AND target_reply_message_id=$3",
    )
    .bind(company.as_uuid())
    .bind(proof.receipt())
    .bind(answer.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(denied)?;
    let run = crate::domain::workflow::RunId::new(run);
    super::workflow::sandbox_run::require_live_on(tx, company, run).await?;
    super::workflow::knowledge::raise_content_level_on(tx, company, run, proof.level()).await?;
    let payload = super::workflow::message_intents::trigger_input_on(tx, company, message).await?;
    let result = super::workflow::reply_waits::deliver_on(
        tx,
        &IngressReply {
            company,
            thread,
            answers: answer,
            responder: Some(proof.author().as_uuid()),
            in_app: true,
            event: WorkflowEventId(intent),
            payload: payload.to_value(),
            park_grace_until: chrono::Utc::now(),
        },
    )
    .await?;
    if result != ReplyIngress::Recorded(run) {
        return Err(AppError::Conflict(
            "The sandbox reply is no longer owed".into(),
        ));
    }
    sqlx::query(
        "UPDATE workflow_message_intents SET state='done',outcome='matched',matched_run_id=$3
          WHERE company_id=$1 AND id=$2 AND sandbox_control_id=$4 AND state='pending'",
    )
    .bind(company.as_uuid())
    .bind(intent)
    .bind(run.as_uuid())
    .bind(proof.receipt())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[async_trait]
impl SandboxFixtureStore for PostgresPersistence {
    async fn attach_model_script(
        &self,
        controller: SandboxController<'_>,
        scope: SandboxFixtureScope,
        script: serde_json::Value,
    ) -> AppResult<()> {
        crate::application::workflow::agent::SandboxModelScript::from_stored(script.clone())?;
        let controller = Controller::from_command(controller, scope.company)?;
        let mut tx = self.pool().begin().await?;
        lock_fixture_on(&mut tx, scope, controller).await?;
        let prior: Option<(i16, serde_json::Value)> = sqlx::query_as(
            "SELECT content_level::smallint, script FROM sandbox_model_scripts WHERE company_id=$1 AND run_id=$2 AND execution_id=$3",
        ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
            .fetch_optional(&mut *tx).await?;
        if let Some(prior) = prior {
            return same_fixture(prior == (scope.level.as_i16(), script));
        }
        sqlx::query("INSERT INTO sandbox_model_scripts(company_id,run_id,execution_id,content_level,script) VALUES($1,$2,$3,$4,$5)")
            .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
            .bind(scope.level.as_i16()).bind(script).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn attach_effect_fixture(
        &self,
        controller: SandboxController<'_>,
        fixture: SandboxEffectFixture,
    ) -> AppResult<()> {
        let scope = fixture.scope;
        let controller = Controller::from_command(controller, scope.company)?;
        let mut tx = self.pool().begin().await?;
        lock_fixture_on(&mut tx, scope, controller).await?;
        attach_effect_fixture_on(&mut tx, fixture).await?;
        tx.commit().await?;
        Ok(())
    }
    async fn attach_declared_memory_seed(
        &self,
        controller: SandboxController<'_>,
        scope: SandboxFixtureScope,
        key: &IdempotencyKey,
    ) -> AppResult<()> {
        use crate::adapters::persistence::workflow::{
            memory_seed_target_on, sandbox_step_fixture_identity,
        };
        use crate::application::workflow::{actions::SandboxEffectKind, memory::LOAD};
        use crate::domain::workflow::TypeName;

        let controller = Controller::from_command(controller, scope.company)?;
        let Controller::Eval(eval) = controller else {
            return Err(denied());
        };
        let mut tx = self.pool().begin().await?;
        lock_fixture_on(&mut tx, scope, controller).await?;
        let (unit, label, arguments) = memory_seed_target_on(&mut tx, scope).await?;
        let (level, ceiling, digest, bytes): (i16, i16, String, Vec<u8>) = sqlx::query_as(
            "SELECT seed.content_level::smallint,sandbox.access_level_ceiling::smallint,seed.digest,seed.result
             FROM sandbox_setup_memory_seeds AS seed
             JOIN sandbox_setup_installs AS install ON (install.company_id,install.source_company_id)=(seed.company_id,seed.source_company_id)
             JOIN sandbox_companies AS sandbox ON (sandbox.company_id,sandbox.source_company_id)=(seed.company_id,seed.source_company_id)
             JOIN departments AS unit ON (unit.company_id,unit.id)=(seed.company_id,seed.unit_id) AND unit.archived_at IS NULL
             WHERE seed.company_id=$1 AND seed.key=$2 AND seed.unit_id=$3 AND seed.content_level=$4
               AND sandbox.kind='eval_attempt' AND sandbox.locked_by_eval_run_id=$5 AND install.eval_run_id=$5
               AND seed.restored_snapshot_digest=install.snapshot_digest AND install.snapshot_digest=sandbox.setup_snapshot_digest",
        ).bind(scope.company.as_uuid()).bind(key.as_str()).bind(unit.as_uuid()).bind(scope.level.as_i16())
            .bind(eval).fetch_optional(&mut *tx).await?.ok_or_else(denied)?;
        let mut result =
            crate::adapters::persistence::blueprint_apply::sandbox_setup::verify_memory_seed(
                key.as_str(),
                level,
                ceiling,
                &digest,
                &bytes,
            )?;
        for item in result["items"].as_array_mut().ok_or_else(denied)? {
            item["scope"] = json!(label);
        }
        let (logical_key, argument_digest) =
            sandbox_step_fixture_identity(scope.execution, LOAD, &arguments)?;
        attach_effect_fixture_on(
            &mut tx,
            SandboxEffectFixture {
                scope,
                kind: SandboxEffectKind::Memory,
                operation: TypeName::parse(LOAD).map_err(|_| denied())?,
                logical_key: IdempotencyKey::parse(logical_key)?,
                argument_digest,
                result,
            },
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

async fn attach_effect_fixture_on(
    tx: &mut Transaction<'_, Postgres>,
    fixture: SandboxEffectFixture,
) -> AppResult<()> {
    use crate::app_error::SandboxFailure;
    if serde_json::to_vec(&fixture.result).map_or(true, |encoded| encoded.len() > 65536) {
        return Err(SandboxFailure::UnexpectedFixture.into());
    }
    let scope = fixture.scope;
    let prior: Option<(String, String, i16, serde_json::Value)> = sqlx::query_as(
            "SELECT operation,argument_digest,content_level::smallint,result FROM sandbox_effect_fixtures
               WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND kind=$4 AND logical_key=$5",
        ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
            .bind(fixture.kind.as_str()).bind(fixture.logical_key.as_str()).fetch_optional(&mut **tx).await?;
    if let Some(prior) = prior {
        return same_fixture(
            prior
                == (
                    fixture.operation.as_str().to_owned(),
                    fixture.argument_digest.as_str().to_owned(),
                    scope.level.as_i16(),
                    fixture.result,
                ),
        );
    }
    let captured: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM sandbox_intercepted_effects WHERE company_id=$1 AND kind=$2 AND logical_key=$3)",
        ).bind(scope.company.as_uuid()).bind(fixture.kind.as_str()).bind(fixture.logical_key.as_str())
            .fetch_one(&mut **tx).await?;
    if captured {
        return Err(SandboxFailure::UnexpectedFixture.into());
    }
    sqlx::query(
            "INSERT INTO sandbox_effect_fixtures(company_id,run_id,execution_id,kind,logical_key,operation,argument_digest,content_level,result)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
            .bind(fixture.kind.as_str()).bind(fixture.logical_key.as_str()).bind(fixture.operation.as_str())
            .bind(fixture.argument_digest.as_str()).bind(scope.level.as_i16()).bind(fixture.result)
            .execute(&mut **tx).await?;
    Ok(())
}

async fn lock_fixture_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: SandboxFixtureScope,
    controller: Controller,
) -> AppResult<()> {
    lock_controller_on(tx, scope.company, controller).await?;
    super::workflow::sandbox_run::require_live_on(tx, scope.company, scope.run).await?;
    let (operator, eval) = controller.columns();
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM workflow_runs AS run
            JOIN workflow_executions AS execution ON execution.company_id=run.company_id AND execution.run_id=run.id
            JOIN sandbox_control_receipts AS receipt ON receipt.company_id=run.company_id AND receipt.id=run.origin_sandbox_control_id
           WHERE run.company_id=$1 AND run.id=$2 AND execution.id=$3 AND run.knowledge_ceiling >= $4
           AND (receipt.operator_user_id,receipt.eval_run_id) IS NOT DISTINCT FROM ($5::uuid,$6::uuid)
           AND ($5::uuid IS NULL OR EXISTS (SELECT 1 FROM membership_of($5,run.company_id) AS member
               WHERE member.content_access_level >= $4))
        )",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .bind(scope.level.as_i16()).bind(operator).bind(eval).fetch_one(&mut **tx).await?;
    if allowed { Ok(()) } else { Err(denied()) }
}

fn same_fixture(same: bool) -> AppResult<()> {
    if same {
        Ok(())
    } else {
        Err(AppError::Conflict(
            "A different fixture already owns this execution occurrence".into(),
        ))
    }
}
