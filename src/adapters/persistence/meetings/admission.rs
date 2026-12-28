use async_trait::async_trait;
use chrono::{DateTime, Utc};
use secrecy::{ExposeSecret, SecretString};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    adapters::persistence::{
        PostgresPersistence,
        channel_gate::{ChannelGateAccess, ChannelGateKey, acquire_channel_gate_on},
        company_invite::authority::{self as company_level_authority, TeamScope},
        credentials::{CredentialContext, envelope::MeetingCredentialSlot},
    },
    app_error::{AppError, AppResult},
    application::meetings::{
        dispatch::{
            AdmissionSource, AdmitMeeting, JoinCommand, JoinConfirmation, MeetingAccepted,
            MeetingActor, MeetingAdmissionStore, MeetingReadiness, MeetingSettings, MeetingTarget,
            RecordingMode, SettingsChange, bad_request,
        },
        ports::MeetingProviderKind,
    },
    entities::{
        access_level::{AccessLevel, LevelActor},
        channel::{ChannelAccessMode, participant_authorized, room_participant_authorized},
        meeting::{MeetingJoinUrl, MeetingSessionId, MeetingSessionStatus, ScopedMeeting},
    },
};

use super::{
    leases::database_now,
    transitions::{
        MeetingAuditActor, enqueue_cleanup, enqueue_meeting_dispatch_on, load_session,
        set_meeting_audit_actor_on,
    },
};

pub(super) fn hidden() -> AppError {
    AppError::NotFound("Meeting is unavailable.".into())
}

pub(super) fn conflict(message: &'static str) -> AppError {
    AppError::Conflict(message.into())
}

#[derive(sqlx::FromRow)]
pub(super) struct SettingsRow {
    pub revision: i64,
    pub enabled: bool,
    pub remote_enabled: bool,
    pub in_person_enabled: bool,
    pub remote_capture_epoch: i64,
    pub in_person_capture_epoch: i64,
    pub provider_account_id: Option<Uuid>,
    pub provider_kind: Option<String>,
    pub max_concurrent_meetings: i32,
    pub max_meeting_duration_minutes: i32,
    pub transcript_retention_days: i32,
    pub allow_audio_retention: bool,
    pub default_bot_display_name: String,
}

impl SettingsRow {
    pub(super) fn remote_session_enabled(&self, epoch: i64) -> bool {
        self.enabled && self.remote_enabled && self.remote_capture_epoch == epoch
    }

    pub(super) fn recording_session_enabled(&self, epoch: i64) -> bool {
        self.enabled && self.in_person_enabled && self.in_person_capture_epoch == epoch
    }

    fn kind(&self) -> AppResult<Option<MeetingProviderKind>> {
        self.provider_kind
            .as_deref()
            .map(|kind| MeetingProviderKind::from_code(kind).ok_or_else(hidden))
            .transpose()
    }

    fn view(self, readiness: MeetingReadiness) -> AppResult<MeetingSettings> {
        Ok(MeetingSettings {
            provider: self.kind()?,
            revision: self.revision,
            enabled: self.enabled,
            remote_enabled: self.remote_enabled,
            in_person_enabled: self.in_person_enabled,
            has_provider_credentials: self.provider_account_id.is_some(),
            max_concurrent_meetings: self.max_concurrent_meetings,
            max_meeting_duration_minutes: self.max_meeting_duration_minutes,
            default_bot_display_name: self.default_bot_display_name,
            readiness,
        })
    }

    fn admits(&self, source: &AdmissionSource, readiness: MeetingReadiness) -> AppResult<()> {
        let enabled = match source {
            AdmissionSource::Bot(_) => {
                self.remote_enabled && self.kind()?.is_some_and(|kind| readiness.provider(kind))
            }
            AdmissionSource::Recording(_) => self.in_person_enabled,
        };
        if !self.enabled || !enabled || !readiness.allows(source) {
            return Err(AppError::Conflict(
                "This meeting capture mode is unavailable.".into(),
            ));
        }
        Ok(())
    }
}

pub(super) async fn cleanup_ready_on(
    tx: &mut PgConnection,
    company: Uuid,
    readiness: MeetingReadiness,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM meeting_company_teardowns WHERE company_id=$1)
            AND NOT EXISTS(SELECT 1 FROM memory_tenants
                WHERE company_id=$1 AND provisioner_credential_id IS DISTINCT FROM $2::uuid)",
    )
    .bind(company)
    .bind(readiness.memory_provisioner)
    .fetch_one(tx)
    .await?)
}

async fn require_cleanup_on(
    tx: &mut PgConnection,
    company: Uuid,
    readiness: MeetingReadiness,
) -> AppResult<()> {
    if !cleanup_ready_on(tx, company, readiness).await? {
        return Err(conflict("Meeting cleanup is unavailable for this company."));
    }
    Ok(())
}

pub(super) async fn lock_settings(tx: &mut PgConnection, company: Uuid) -> AppResult<SettingsRow> {
    Ok(sqlx::query_as(
        "SELECT revision,enabled,remote_enabled,in_person_enabled,provider_account_id,provider_kind,
             remote_capture_epoch,in_person_capture_epoch,
             max_concurrent_meetings,max_meeting_duration_minutes,transcript_retention_days,allow_audio_retention,default_bot_display_name
         FROM company_meeting_settings WHERE company_id=$1 FOR UPDATE",
    ).bind(company).fetch_optional(tx).await?.ok_or_else(hidden)?)
}

pub(super) async fn reserve_slot(
    tx: &mut PgConnection,
    company: Uuid,
    settings: &SettingsRow,
) -> AppResult<()> {
    if reserved_count(tx, company).await? >= i64::from(settings.max_concurrent_meetings) {
        return Err(conflict(
            "The company's meeting capture limit has been reached.",
        ));
    }
    Ok(())
}

async fn reserved_count(tx: &mut PgConnection, company: Uuid) -> AppResult<i64> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM meeting_sessions WHERE company_id=$1 AND capture_reserved_at IS NOT NULL")
        .bind(company).fetch_one(tx).await?)
}

pub(super) async fn authorized_tx(
    p: &PostgresPersistence,
    actor: MeetingActor,
    target: Option<Uuid>,
) -> AppResult<(Transaction<'_, Postgres>, LevelActor)> {
    let scope = TeamScope {
        company_id: actor.company.as_uuid(),
        actor_id: actor.user,
    };
    let mut tx: Transaction<'_, Postgres> =
        company_level_authority::start_with_accounts(&p.pool, scope, &[]).await?;
    if let Some(channel) = target {
        acquire_channel_gate_on(
            &mut *tx,
            ChannelGateKey::new(scope.company_id, channel),
            ChannelGateAccess::Admit,
        )
        .await?;
    }
    let authority = company_level_authority::lock_team(&mut tx, scope, None)
        .await?
        .actor;
    if !authority.membership.is_team() {
        return Err(hidden());
    }
    Ok((tx, authority))
}

pub(super) async fn inherit_thread_level_on(
    tx: &mut PgConnection,
    actor: MeetingActor,
    mut target: MeetingTarget,
) -> AppResult<MeetingTarget> {
    if let Some(thread) = target.thread_id {
        let channel = target.channel_id.ok_or_else(hidden)?;
        target.access_level = target
            .access_level
            .max(thread_content_level(tx, actor.company.as_uuid(), channel, thread).await?);
    }
    Ok(target)
}

async fn thread_content_level(
    tx: &mut PgConnection,
    company: Uuid,
    channel: Uuid,
    thread: Uuid,
) -> AppResult<AccessLevel> {
    let level: i16 = sqlx::query_scalar(
        "SELECT COALESCE(max(message.access_level::smallint),0)::smallint
         FROM thread_messages AS entry
         JOIN messages AS message ON (message.company_id,message.id)=(entry.company_id,entry.message_id)
         WHERE (entry.company_id,entry.channel_id,entry.thread_id)=($1,$2,$3)
           AND entry.entry_kind='conversation'",
    ).bind(company).bind(channel).bind(thread).fetch_one(tx).await?;
    AccessLevel::try_from(level).map_err(|_| hidden())
}

pub(super) async fn authorize_target(
    tx: &mut PgConnection,
    actor: MeetingActor,
    authority: LevelActor,
    target: MeetingTarget,
) -> AppResult<()> {
    if target.access_level > authority.access_level {
        return Err(hidden());
    }
    let Some(channel) = target.channel_id else {
        return target.thread_id.is_none().then_some(()).ok_or_else(hidden);
    };
    let company = actor.company.as_uuid();
    let (kind, mode): (String, String) = sqlx::query_as(
        "SELECT kind,access_mode FROM channels
         WHERE (company_id,id)=($1,$2) AND enabled AND NOT department_is_archived($1,department_id) FOR SHARE",
    ).bind(company).bind(channel).fetch_optional(&mut *tx).await?.ok_or_else(hidden)?;
    let capabilities: Vec<String> = sqlx::query_scalar(
        "SELECT permission.capability FROM channel_principal_grants AS permission
          JOIN principals AS principal ON (principal.company_id,principal.id)=(permission.company_id,permission.principal_id)
          JOIN users AS account ON account.id=principal.user_id
         WHERE (permission.company_id,permission.channel_id,principal.user_id)=($1,$2,$3)
           AND (permission.provenance IN ('department_membership','room_membership') OR account.email_verified_at IS NOT NULL)
           AND ($4<>'room' OR permission.provenance='room_membership')
         FOR SHARE OF permission",
    ).bind(company).bind(channel).bind(actor.user).bind(&kind).fetch_all(&mut *tx).await?;
    let has = |capability| capabilities.iter().any(|fact| fact == capability);
    let public = mode == "public";
    let viewable = public || authority.membership.is_owner() || has("view");
    let can_post = match kind.as_str() {
        "room" => room_participant_authorized(authority.membership, has("participate")),
        "desk" if mode == "public" || mode == "members" => participant_authorized(
            if public {
                ChannelAccessMode::Public
            } else {
                ChannelAccessMode::Members
            },
            has("participate"),
            authority.membership.is_owner(),
        ),
        _ => false,
    };
    if !can_post || !viewable {
        return Err(hidden());
    }
    if let Some(thread) = target.thread_id {
        let exact: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM threads WHERE (company_id,channel_id,id)=($1,$2,$3) FOR SHARE",
        )
        .bind(company)
        .bind(channel)
        .bind(thread)
        .fetch_optional(&mut *tx)
        .await?;
        if exact.is_none()
            || thread_content_level(tx, company, channel, thread).await? > target.access_level
        {
            return Err(hidden());
        }
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
pub(super) struct TargetRow {
    pub requested_by_user_id: Option<Uuid>,
    pub channel_id: Option<Uuid>,
    pub thread_id: Option<Uuid>,
    pub access_level: i16,
}

impl TargetRow {
    pub(super) fn target(&self) -> AppResult<MeetingTarget> {
        Ok(MeetingTarget {
            channel_id: self.channel_id,
            thread_id: self.thread_id,
            access_level: AccessLevel::try_from(self.access_level)
                .map_err(|why| AppError::Internal(why.into()))?,
        })
    }
}

pub(super) async fn session_target(
    db: &mut PgConnection,
    meeting: ScopedMeeting,
) -> AppResult<TargetRow> {
    Ok(sqlx::query_as(
        "SELECT requested_by_user_id,channel_id,thread_id,access_level FROM meeting_sessions
          WHERE (company_id,id)=($1,$2) AND deletion_requested_at IS NULL AND status<>'deleted'",
    )
    .bind(meeting.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .fetch_optional(db)
    .await?
    .ok_or_else(hidden)?)
}

pub(super) async fn requester_tx(
    p: &PostgresPersistence,
    actor: MeetingActor,
    meeting: ScopedMeeting,
) -> AppResult<Transaction<'_, Postgres>> {
    if actor.company != meeting.company {
        return Err(hidden());
    }
    let observed = session_target(&mut *p.pool.acquire().await?, meeting).await?;
    if observed.requested_by_user_id != Some(actor.user) {
        return Err(hidden());
    }
    let (mut tx, authority) = authorized_tx(p, actor, observed.channel_id).await?;
    let target = session_target(&mut tx, meeting).await?;
    if target.requested_by_user_id != Some(actor.user) || target.channel_id != observed.channel_id {
        return Err(hidden());
    }
    authorize_target(&mut tx, actor, authority, target.target()?).await?;
    Ok(tx)
}

pub(super) fn visibility(target: MeetingTarget) -> &'static str {
    if target.channel_id.is_some() {
        "channel_shared"
    } else {
        "private_requester"
    }
}

fn fingerprint(command: &AdmitMeeting) -> AppResult<[u8; 32]> {
    let source = match &command.source {
        AdmissionSource::Bot(url) => serde_json::json!(["bot", url.provider_value()]),
        AdmissionSource::Recording(RecordingMode::Microphone) => serde_json::json!(["microphone"]),
        AdmissionSource::Recording(RecordingMode::File { bytes }) => {
            serde_json::json!(["file", bytes])
        }
    };
    let data = serde_json::to_vec(&(
        command.target,
        &command.title,
        command.consent_confirmed,
        source,
    ))
    .map_err(|_| bad_request("Meeting fields are invalid."))?;
    Ok(Sha256::digest(data).into())
}

async fn replay(
    tx: &mut PgConnection,
    actor: MeetingActor,
    key: Uuid,
    digest: &[u8; 32],
) -> AppResult<Option<MeetingAccepted>> {
    let row: Option<(Uuid, Vec<u8>, String, bool)> = sqlx::query_as(
        "SELECT receipt.meeting_session_id,receipt.request_sha256,session.status,session.deletion_requested_at IS NULL
           FROM meeting_admission_receipts AS receipt
           JOIN meeting_sessions AS session ON (session.company_id,session.id)=(receipt.company_id,receipt.meeting_session_id)
          WHERE (receipt.company_id,receipt.requester,receipt.operation_key)=($1,$2,$3)",
    ).bind(actor.company.as_uuid()).bind(actor.user).bind(key).fetch_optional(tx).await?;
    let Some((id, existing, state, live)) = row else {
        return Ok(None);
    };
    if !live || state == "deleted" {
        return Err(hidden());
    }
    if existing != digest.as_slice() {
        return Err(conflict(
            "The meeting request key was already used with different input.",
        ));
    }
    let status = MeetingSessionStatus::from_code(&state).ok_or_else(hidden)?;
    Ok(Some(MeetingAccepted {
        id,
        status,
        replay: true,
    }))
}

async fn create_on(
    p: &PostgresPersistence,
    tx: &mut PgConnection,
    command: AdmitMeeting,
    readiness: MeetingReadiness,
    settings: &SettingsRow,
) -> AppResult<MeetingAccepted> {
    if !command.consent_confirmed {
        return Err(bad_request("Affirmative recording consent is required."));
    }
    let digest = fingerprint(&command)?;
    if let Some(repeated) = replay(tx, command.actor, command.key, &digest).await? {
        return Ok(repeated);
    }
    settings.admits(&command.source, readiness)?;
    require_cleanup_on(tx, command.actor.company.as_uuid(), readiness).await?;
    reserve_slot(tx, command.actor.company.as_uuid(), settings).await?;
    let meeting = ScopedMeeting {
        company: command.actor.company,
        session: MeetingSessionId::random(),
    };
    let session_id = meeting.session.as_uuid();
    let tenant = meeting.company.as_uuid();
    let now = database_now(tx).await?;
    let (source, status, platform, envelope, deadline) = match &command.source {
        AdmissionSource::Bot(url) => (
            "remote_bot",
            MeetingSessionStatus::Scheduled,
            Some(url.platform().as_str()),
            Some(p.seal_meeting_join_url(meeting, url)?),
            None,
        ),
        AdmissionSource::Recording(_) => (
            "in_person",
            MeetingSessionStatus::Recording,
            None,
            None,
            Some(now + chrono::Duration::minutes(i64::from(settings.max_meeting_duration_minutes))),
        ),
    };
    set_meeting_audit_actor_on(tx, MeetingAuditActor::User(command.actor.user)).await?;
    sqlx::query(
        "INSERT INTO meeting_sessions(id,company_id,requested_by_user_id,source,status,meeting_title,
            consent_confirmed_at,consent_confirmed_by_user_id,visibility,access_level,channel_id,thread_id,
            platform,encrypted_join_url,capture_reserved_at,capture_deadline_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$3,$8,$9,$10,$11,$12,$13,$7,$14)",
    ).bind(session_id).bind(tenant).bind(command.actor.user).bind(source).bind(status.as_str())
        .bind(command.title).bind(now).bind(visibility(command.target)).bind(command.target.access_level.as_i16())
        .bind(command.target.channel_id).bind(command.target.thread_id).bind(platform).bind(envelope)
        .bind(deadline).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO meeting_admission_receipts VALUES ($1,$2,$3,$4,$5)")
        .bind(tenant)
        .bind(command.actor.user)
        .bind(command.key)
        .bind(digest.as_slice())
        .bind(session_id)
        .execute(&mut *tx)
        .await?;
    match command.source {
        AdmissionSource::Bot(_) => enqueue_meeting_dispatch_on(tx, meeting, 1, 0).await?,
        AdmissionSource::Recording(mode) => {
            let (mode, bytes) = match mode {
                RecordingMode::Microphone => ("microphone", None),
                RecordingMode::File { bytes } => (
                    "file",
                    Some(i64::try_from(bytes).map_err(|_| bad_request("Invalid file length."))?),
                ),
            };
            sqlx::query("INSERT INTO meeting_recordings(company_id,meeting_session_id,mode,expected_file_bytes,started_at)
                VALUES ($1,$2,$3,$4,$5)")
                .bind(tenant).bind(session_id).bind(mode).bind(bytes).bind(now).execute(tx).await?;
        }
    }
    Ok(MeetingAccepted {
        id: session_id,
        status,
        replay: false,
    })
}

#[derive(sqlx::FromRow)]
struct ConfirmationRow {
    id: Uuid,
    actor_id: Uuid,
    operation_key: Uuid,
    channel_id: Option<Uuid>,
    thread_id: Option<Uuid>,
    access_level: i16,
    request_sha256: Vec<u8>,
    encrypted_join_url: Option<String>,
    expires_at: DateTime<Utc>,
    consumed_at: Option<DateTime<Utc>>,
}

const CONFIRMATION: &str =
    "id,actor_id,operation_key,channel_id,thread_id,access_level,request_sha256,
    encrypted_join_url,expires_at,consumed_at";

impl ConfirmationRow {
    fn target(&self) -> AppResult<MeetingTarget> {
        TargetRow {
            requested_by_user_id: Some(self.actor_id),
            channel_id: self.channel_id,
            thread_id: self.thread_id,
            access_level: self.access_level,
        }
        .target()
    }

    fn view(&self) -> AppResult<JoinConfirmation> {
        Ok(JoinConfirmation {
            id: self.id,
            target: self.target()?,
            expires_at: self.expires_at,
        })
    }
}

fn confirmation_context(actor: MeetingActor, id: Uuid) -> CredentialContext {
    CredentialContext::meeting_credential(
        actor.company.as_uuid(),
        id,
        MeetingCredentialSlot::ConfirmationUrl,
    )
}

async fn find_confirmation(
    tx: &mut PgConnection,
    actor: MeetingActor,
    id: Uuid,
) -> AppResult<ConfirmationRow> {
    Ok(sqlx::query_as(&format!(
        "SELECT {CONFIRMATION} FROM meeting_join_confirmations
        WHERE (company_id,actor_id,id)=($1,$2,$3) FOR UPDATE"
    ))
    .bind(actor.company.as_uuid())
    .bind(actor.user)
    .bind(id)
    .fetch_optional(tx)
    .await?
    .ok_or_else(hidden)?)
}

pub(super) async fn expire_join_confirmations(p: &PostgresPersistence) -> AppResult<()> {
    sqlx::query(
        "WITH expired AS (
        SELECT id FROM meeting_join_confirmations
        WHERE expires_at<=clock_timestamp() AND encrypted_join_url IS NOT NULL
        ORDER BY expires_at,id LIMIT 32 FOR UPDATE SKIP LOCKED
    ) UPDATE meeting_join_confirmations AS confirmation SET encrypted_join_url=NULL
      FROM expired WHERE confirmation.id=expired.id",
    )
    .execute(&p.pool)
    .await?;
    Ok(())
}

pub(super) async fn propose_on(
    p: &PostgresPersistence,
    tx: &mut PgConnection,
    command: JoinCommand,
    readiness: MeetingReadiness,
) -> AppResult<JoinConfirmation> {
    let join = AdmitMeeting {
        actor: command.actor,
        target: command.target,
        key: command.key,
        title: "Meeting".into(),
        consent_confirmed: true,
        source: AdmissionSource::Bot(command.join),
    };
    let company = join.actor.company.as_uuid();
    lock_settings(tx, company)
        .await?
        .admits(&join.source, readiness)?;
    require_cleanup_on(tx, company, readiness).await?;
    let digest = fingerprint(&join)?;
    let id = Uuid::new_v4();
    let AdmissionSource::Bot(url) = join.source else {
        return Err(hidden());
    };
    let envelope = p.credential_cipher()?.seal_envelope(
        &confirmation_context(join.actor, id),
        &SecretString::from(url.provider_value().to_owned()),
    )?;
    sqlx::query("INSERT INTO meeting_join_confirmations
        (id,company_id,actor_id,operation_key,channel_id,thread_id,access_level,request_sha256,encrypted_join_url,expires_at)
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,clock_timestamp()+interval '10 minutes')
        ON CONFLICT(company_id,actor_id,operation_key) DO NOTHING")
        .bind(id).bind(join.actor.company.as_uuid()).bind(join.actor.user).bind(join.key)
        .bind(join.target.channel_id).bind(join.target.thread_id).bind(join.target.access_level.as_i16())
        .bind(digest.as_slice()).bind(envelope).execute(&mut *tx).await?;
    let saved: ConfirmationRow = sqlx::query_as(&format!(
        "SELECT {CONFIRMATION} FROM meeting_join_confirmations
        WHERE (company_id,actor_id,operation_key)=($1,$2,$3)"
    ))
    .bind(join.actor.company.as_uuid())
    .bind(join.actor.user)
    .bind(join.key)
    .fetch_one(&mut *tx)
    .await?;
    if saved.request_sha256 != digest.as_slice() {
        return Err(conflict(
            "The confirmation key was already used with different input.",
        ));
    }
    if saved.expires_at <= database_now(tx).await? && saved.consumed_at.is_none() {
        return Err(hidden());
    }
    saved.view()
}

#[async_trait]
impl MeetingAdmissionStore for PostgresPersistence {
    async fn preflight_file(
        &self,
        command: &AdmitMeeting,
        readiness: MeetingReadiness,
    ) -> AppResult<Option<MeetingAccepted>> {
        let (mut tx, authority) =
            authorized_tx(self, command.actor, command.target.channel_id).await?;
        let settings = lock_settings(&mut tx, command.actor.company.as_uuid()).await?;
        authorize_target(&mut tx, command.actor, authority, command.target).await?;
        let digest = fingerprint(command)?;
        let repeated = replay(&mut tx, command.actor, command.key, &digest).await?;
        if repeated.is_none() {
            settings.admits(&command.source, readiness)?;
            require_cleanup_on(&mut tx, command.actor.company.as_uuid(), readiness).await?;
        }
        tx.commit().await?;
        Ok(repeated)
    }

    async fn create(
        &self,
        command: AdmitMeeting,
        readiness: MeetingReadiness,
    ) -> AppResult<MeetingAccepted> {
        command.target.validate()?;
        let (mut tx, authority) =
            authorized_tx(self, command.actor, command.target.channel_id).await?;
        let settings = lock_settings(&mut tx, command.actor.company.as_uuid()).await?;
        authorize_target(&mut tx, command.actor, authority, command.target).await?;
        let result = create_on(self, &mut tx, command, readiness, &settings).await?;
        tx.commit().await?;
        Ok(result)
    }

    async fn propose(
        &self,
        mut command: JoinCommand,
        readiness: MeetingReadiness,
    ) -> AppResult<JoinConfirmation> {
        let (mut tx, authority) =
            authorized_tx(self, command.actor, command.target.channel_id).await?;
        command.target = inherit_thread_level_on(&mut tx, command.actor, command.target).await?;
        authorize_target(&mut tx, command.actor, authority, command.target).await?;
        let view = propose_on(self, &mut tx, command, readiness).await?;
        tx.commit().await?;
        Ok(view)
    }

    async fn confirmation(&self, actor: MeetingActor, id: Uuid) -> AppResult<JoinConfirmation> {
        let hint = find_confirmation(&mut *self.pool.acquire().await?, actor, id).await?;
        let (mut tx, authority) = authorized_tx(self, actor, hint.channel_id).await?;
        let current = find_confirmation(&mut tx, actor, id).await?;
        authorize_target(&mut tx, actor, authority, current.target()?).await?;
        if current.encrypted_join_url.is_none()
            || current.expires_at <= database_now(&mut tx).await?
        {
            return Err(hidden());
        }
        let view = current.view()?;
        tx.commit().await?;
        Ok(view)
    }

    async fn confirm(
        &self,
        actor: MeetingActor,
        id: Uuid,
        consent: bool,
        readiness: MeetingReadiness,
    ) -> AppResult<MeetingAccepted> {
        if !consent {
            return Err(bad_request("Affirmative recording consent is required."));
        }
        let hint = find_confirmation(&mut *self.pool.acquire().await?, actor, id).await?;
        let (mut tx, authority) = authorized_tx(self, actor, hint.channel_id).await?;
        let settings = lock_settings(&mut tx, actor.company.as_uuid()).await?;
        let current = find_confirmation(&mut tx, actor, id).await?;
        let target = current.target()?;
        authorize_target(&mut tx, actor, authority, target).await?;
        let digest: [u8; 32] = current.request_sha256.try_into().map_err(|_| hidden())?;
        if current.consumed_at.is_some() {
            return replay(&mut tx, actor, current.operation_key, &digest)
                .await?
                .ok_or_else(hidden);
        }
        if current.expires_at <= database_now(&mut tx).await? {
            return Err(hidden());
        }
        let envelope = current.encrypted_join_url.ok_or_else(hidden)?;
        let url = self
            .credential_cipher()?
            .open_envelope(&confirmation_context(actor, id), &envelope)?;
        let join_url = MeetingJoinUrl::parse(url.expose_secret()).map_err(|_| hidden())?;
        let command = AdmitMeeting {
            actor,
            target,
            key: current.operation_key,
            title: "Meeting".into(),
            consent_confirmed: true,
            source: AdmissionSource::Bot(join_url),
        };
        if fingerprint(&command)? != digest {
            return Err(hidden());
        }
        let result = create_on(self, &mut tx, command, readiness, &settings).await?;
        sqlx::query("UPDATE meeting_join_confirmations SET encrypted_join_url=NULL,consumed_at=clock_timestamp()
            WHERE (company_id,actor_id,id)=($1,$2,$3) AND consumed_at IS NULL")
            .bind(actor.company.as_uuid()).bind(actor.user).bind(id).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(result)
    }

    async fn leave(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<MeetingAccepted> {
        let mut tx = requester_tx(self, actor, meeting).await?;
        lock_settings(&mut tx, actor.company.as_uuid()).await?;
        set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::User(actor.user)).await?;
        let result = cancel_on(&mut tx, meeting, Some(actor.user), false).await?;
        tx.commit().await?;
        Ok(result)
    }

    async fn share_completed(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
        target: MeetingTarget,
    ) -> AppResult<MeetingAccepted> {
        if actor.company != meeting.company || target.channel_id.is_none() {
            return Err(hidden());
        }
        let (mut tx, authority) = authorized_tx(self, actor, target.channel_id).await?;
        let session = load_session(&mut tx, meeting).await?.ok_or_else(hidden)?;
        let current = session_target(&mut tx, meeting).await?;
        if current.requested_by_user_id != Some(actor.user) {
            return Err(hidden());
        }
        if session.status != "completed" {
            return Err(conflict("Only a completed meeting can be shared."));
        }
        let old_target = current.target()?;
        let replay = old_target.channel_id.is_some();
        if replay
            && (old_target.channel_id != target.channel_id
                || old_target.thread_id != target.thread_id
                || target.access_level > old_target.access_level)
        {
            return Err(conflict(
                "This meeting already has a different publication target or level.",
            ));
        }
        let mut target = inherit_thread_level_on(&mut tx, actor, target).await?;
        target.access_level = target.access_level.max(old_target.access_level);
        authorize_target(&mut tx, actor, authority, target).await?;
        if !replay {
            set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::User(actor.user)).await?;
            sqlx::query("UPDATE meeting_sessions SET visibility='channel_shared',channel_id=$3,thread_id=$4,
                access_level=$5,updated_at=clock_timestamp() WHERE (company_id,id)=($1,$2)")
                .bind(session.company_id).bind(session.id).bind(target.channel_id).bind(target.thread_id)
                .bind(i16::from(target.access_level)).execute(&mut *tx).await?;
            super::transitions::enqueue(&mut tx, meeting, session.generation, "publish", 0).await?;
        }
        tx.commit().await?;
        Ok(MeetingAccepted {
            id: session.id,
            status: MeetingSessionStatus::Completed,
            replay,
        })
    }

    async fn settings(
        &self,
        actor: MeetingActor,
        readiness: MeetingReadiness,
    ) -> AppResult<MeetingSettings> {
        let (mut tx, authority) = authorized_tx(self, actor, None).await?;
        if !authority.membership.administers_company() {
            return Err(hidden());
        }
        ensure_settings(&mut tx, actor.company.as_uuid()).await?;
        let company = actor.company.as_uuid();
        let cleanup = cleanup_ready_on(&mut tx, company, readiness).await?;
        let view = lock_settings(&mut tx, company)
            .await?
            .view(MeetingReadiness {
                remote_consumer: readiness.remote_consumer && cleanup,
                recording_consumer: readiness.recording_consumer && cleanup,
                ..readiness
            })?;
        tx.commit().await?;
        Ok(view)
    }

    async fn change_settings(
        &self,
        actor: MeetingActor,
        change: SettingsChange,
        readiness: MeetingReadiness,
    ) -> AppResult<MeetingSettings> {
        update_settings(self, actor, change, readiness).await
    }
}

async fn ensure_settings(tx: &mut PgConnection, company: Uuid) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO company_meeting_settings(company_id) VALUES ($1) ON CONFLICT DO NOTHING",
    )
    .bind(company)
    .execute(tx)
    .await?;
    Ok(())
}

pub(super) async fn cancel_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    requester: Option<Uuid>,
    recording_only: bool,
) -> AppResult<MeetingAccepted> {
    let session = load_session(tx, meeting).await?.ok_or_else(hidden)?;
    let owner: Option<Uuid> = sqlx::query_scalar(
        "SELECT requested_by_user_id FROM meeting_sessions WHERE (company_id,id)=($1,$2)",
    )
    .bind(session.company_id)
    .bind(session.id)
    .fetch_one(&mut *tx)
    .await?;
    if requester.is_some() && requester != owner || session.deletion_requested_at.is_some() {
        return Err(hidden());
    }
    let state = session.state()?;
    if state == MeetingSessionStatus::Cancelled {
        return Ok(MeetingAccepted {
            id: session.id,
            status: state,
            replay: true,
        });
    }
    let is_recording = state == MeetingSessionStatus::Recording;
    let applicable = if recording_only {
        is_recording
    } else {
        matches!(
            state,
            MeetingSessionStatus::Scheduled
                | MeetingSessionStatus::Dispatching
                | MeetingSessionStatus::WaitingRoom
                | MeetingSessionStatus::InCall
        )
    };
    if !applicable {
        return Err(conflict("This meeting is no longer accepting that action."));
    }
    sqlx::query("UPDATE meeting_sessions SET status='cancelled', terminal_at=clock_timestamp(),
        updated_at=clock_timestamp(), capture_reserved_at=CASE WHEN provider_request_id IS NULL THEN NULL ELSE capture_reserved_at END
        WHERE (company_id,id,generation)=($1,$2,$3) AND ($4::uuid IS NULL OR requested_by_user_id=$4)")
        .bind(session.company_id).bind(session.id).bind(session.generation).bind(requester)
        .execute(&mut *tx).await?;
    if session.provider_request_id.is_some() {
        enqueue_cleanup(tx, &session).await?;
    } else {
        sqlx::query("UPDATE meeting_jobs SET state='cancelled',
            failure_code=CASE WHEN action='fence_capture_uploads' THEN NULL ELSE failure_code END,
            lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
            WHERE (company_id,meeting_session_id,generation)=($1,$2,$3) AND action IN ('dispatch','inspect_audio','fence_capture_uploads')
                AND (state IN ('pending','leased') OR (action='fence_capture_uploads' AND state='failed'))")
            .bind(session.company_id).bind(session.id).bind(session.generation).execute(&mut *tx).await?;
        if is_recording {
            super::transitions::enqueue(tx, meeting, session.generation, "purge_objects", 0)
                .await?;
        }
    }
    Ok(MeetingAccepted {
        id: session.id,
        status: MeetingSessionStatus::Cancelled,
        replay: false,
    })
}

async fn update_settings(
    p: &PostgresPersistence,
    actor: MeetingActor,
    change: SettingsChange,
    readiness: MeetingReadiness,
) -> AppResult<MeetingSettings> {
    let (mut tx, authority) = authorized_tx(p, actor, None).await?;
    if !authority.membership.administers_company() {
        return Err(hidden());
    }
    let company = actor.company.as_uuid();
    ensure_settings(&mut tx, company).await?;
    let before = lock_settings(&mut tx, company).await?;
    if before.revision != change.expected_revision {
        return Err(conflict("Meeting settings changed. Reload and retry."));
    }
    if i64::from(change.max_concurrent_meetings) < reserved_count(&mut tx, company).await? {
        return Err(conflict(
            "The limit is below the number of active captures.",
        ));
    }
    let selected = match &change.credentials {
        Some(credentials) => Some(credentials.kind),
        None => before.kind()?,
    };
    if change.remote_enabled
        && (!readiness.remote_consumer || !selected.is_some_and(|kind| readiness.provider(kind)))
        || change.in_person_enabled && !readiness.recording_consumer
    {
        return Err(conflict(
            "The selected meeting capture mode is unavailable.",
        ));
    }
    if change.enabled && (change.remote_enabled || change.in_person_enabled) {
        require_cleanup_on(&mut tx, actor.company.as_uuid(), readiness).await?;
    }
    if let Some(credentials) = change.credentials {
        super::credentials::install_provider_on(
            p,
            &mut tx,
            company,
            before.provider_account_id,
            credentials,
        )
        .await?;
    }
    set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::User(actor.user)).await?;
    sqlx::query("UPDATE company_meeting_settings SET enabled=$2,remote_enabled=$3,in_person_enabled=$4,
        max_concurrent_meetings=$5,max_meeting_duration_minutes=$6,default_bot_display_name=$7,revision=revision+1
        WHERE company_id=$1")
        .bind(company).bind(change.enabled).bind(change.remote_enabled).bind(change.in_person_enabled)
        .bind(change.max_concurrent_meetings).bind(change.max_meeting_duration_minutes)
        .bind(change.default_bot_display_name).execute(&mut *tx).await?;
    if !change.remote_enabled {
        sqlx::query("UPDATE meeting_calendar_rules SET enabled=false,rule_revision=rule_revision+1,
            configuration_revision=NULL,lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL WHERE company_id=$1
                AND (enabled OR configuration_revision IS NOT NULL)")
            .bind(company).execute(&mut *tx).await?;
    }
    let current = lock_settings(&mut tx, company).await?.view(readiness)?;
    tx.commit().await?;
    Ok(current)
}
