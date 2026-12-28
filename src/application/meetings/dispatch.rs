use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::transport::lease::{ExecutionLease, WorkerId},
    domain::workflow::CompanyId,
    entities::{
        access_level::AccessLevel,
        meeting::{MeetingJobId, MeetingJoinUrl, MeetingSessionStatus, ScopedMeeting},
    },
};

use super::ports::{
    DispatchBotRequest, MeetingEffect, MeetingEgressPolicy, MeetingProviderDirectory,
    MeetingProviderKind, ProviderAccount, ProviderError, ProviderSessionHandle, STT_AUDIO_LIMIT,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeetingTarget {
    pub channel_id: Option<Uuid>,
    pub thread_id: Option<Uuid>,
    pub access_level: AccessLevel,
}

impl MeetingTarget {
    pub fn validate(self) -> AppResult<Self> {
        if self.thread_id.is_some() && self.channel_id.is_none() {
            return Err(bad_request("A meeting thread requires its channel."));
        }
        Ok(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeetingActor {
    pub company: CompanyId,
    pub user: Uuid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingMode {
    Microphone,
    File { bytes: u64 },
}

impl RecordingMode {
    pub fn validate(self) -> AppResult<Self> {
        if let Self::File { bytes } = self
            && (bytes == 0 || bytes > STT_AUDIO_LIMIT as u64)
        {
            return Err(bad_request(
                "The file is outside the configured recording size limit.",
            ));
        }
        Ok(self)
    }
}

pub enum AdmissionSource {
    Bot(MeetingJoinUrl),
    Recording(RecordingMode),
}

pub struct AdmitMeeting {
    pub actor: MeetingActor,
    pub target: MeetingTarget,
    pub key: Uuid,
    pub title: String,
    pub consent_confirmed: bool,
    pub source: AdmissionSource,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct MeetingAccepted {
    pub id: Uuid,
    pub status: MeetingSessionStatus,
    pub replay: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub struct JoinConfirmation {
    pub id: Uuid,
    pub target: MeetingTarget,
    pub expires_at: DateTime<Utc>,
}

pub struct JoinCommand {
    pub actor: MeetingActor,
    pub target: MeetingTarget,
    pub key: Uuid,
    pub join: MeetingJoinUrl,
}

/// A recognized malformed command is still diverted from the usual message pipeline.
pub fn join_command(text: &str) -> Option<AppResult<MeetingJoinUrl>> {
    let mut operands = text.split_whitespace();
    if operands.next()? != "/join-meeting" {
        return None;
    }
    const MAX_COMMAND_BYTES: usize = 4096;
    let invalid = || bad_request("Provide one supported meeting link after /join-meeting.");
    if text.len() > MAX_COMMAND_BYTES {
        return Some(Err(invalid()));
    }
    Some(match (operands.next(), operands.next()) {
        (Some(url), None) => MeetingJoinUrl::parse(url).map_err(|_| invalid()),
        _ => Err(invalid()),
    })
}

pub struct MeetingChatCommand {
    pub binding: crate::entities::transport::ChannelBinding,
    pub author: crate::entities::transport::QualifiedIdentity,
    pub thread: crate::entities::transport::ExternalThreadKey,
    pub message: crate::entities::transport::ExternalMessageKey,
    pub join: AppResult<MeetingJoinUrl>,
}

#[derive(Clone, Copy)]
pub enum MeetingChatDisposition {
    Replied,
    Refused,
    LeaseLost,
}

#[async_trait]
pub trait MeetingChatCommander: Send + Sync {
    async fn process(
        &self,
        inbound: &crate::transport::InboundEventRecord,
        lease: crate::application::transport::lease::ExecutionLease<
            crate::entities::transport::InboundEventId,
        >,
        command: MeetingChatCommand,
    ) -> AppResult<MeetingChatDisposition>;
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct MeetingReadiness {
    pub remote_consumer: bool,
    pub recording_consumer: bool,
    pub file_inspection: bool,
    pub managed_provider: bool,
    pub self_hosted_provider: bool,
    #[serde(skip)]
    pub memory_provisioner: Option<Uuid>,
}

impl MeetingReadiness {
    pub const fn provider(self, kind: MeetingProviderKind) -> bool {
        match kind {
            MeetingProviderKind::Recall => self.managed_provider,
            MeetingProviderKind::SelfHosted => self.self_hosted_provider,
        }
    }

    pub const fn allows(self, source: &AdmissionSource) -> bool {
        match source {
            AdmissionSource::Bot(_) => self.remote_consumer,
            AdmissionSource::Recording(RecordingMode::Microphone) => self.recording_consumer,
            AdmissionSource::Recording(RecordingMode::File { .. }) => {
                self.recording_consumer && self.file_inspection
            }
        }
    }
}

#[derive(Debug, Serialize)]
pub struct MeetingSettings {
    pub revision: i64,
    pub enabled: bool,
    pub remote_enabled: bool,
    pub in_person_enabled: bool,
    pub provider: Option<MeetingProviderKind>,
    pub has_provider_credentials: bool,
    pub max_concurrent_meetings: i32,
    pub max_meeting_duration_minutes: i32,
    pub default_bot_display_name: String,
    pub readiness: MeetingReadiness,
}

pub struct SettingsChange {
    pub expected_revision: i64,
    pub enabled: bool,
    pub remote_enabled: bool,
    pub in_person_enabled: bool,
    pub max_concurrent_meetings: i32,
    pub max_meeting_duration_minutes: i32,
    pub default_bot_display_name: String,
    pub credentials: Option<ProviderCredentials>,
}

pub struct ProviderCredentials {
    pub kind: MeetingProviderKind,
    pub api_key: SecretString,
    pub webhook_secret: SecretString,
}

#[async_trait]
pub trait MeetingAdmissionStore: Send + Sync {
    async fn preflight_file(
        &self,
        command: &AdmitMeeting,
        readiness: MeetingReadiness,
    ) -> AppResult<Option<MeetingAccepted>>;
    async fn create(
        &self,
        command: AdmitMeeting,
        readiness: MeetingReadiness,
    ) -> AppResult<MeetingAccepted>;
    async fn propose(
        &self,
        command: JoinCommand,
        readiness: MeetingReadiness,
    ) -> AppResult<JoinConfirmation>;
    async fn confirmation(&self, actor: MeetingActor, id: Uuid) -> AppResult<JoinConfirmation>;
    async fn confirm(
        &self,
        actor: MeetingActor,
        id: Uuid,
        consent: bool,
        readiness: MeetingReadiness,
    ) -> AppResult<MeetingAccepted>;
    async fn leave(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<MeetingAccepted>;
    async fn share_completed(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
        target: MeetingTarget,
    ) -> AppResult<MeetingAccepted>;
    async fn settings(
        &self,
        actor: MeetingActor,
        readiness: MeetingReadiness,
    ) -> AppResult<MeetingSettings>;
    async fn change_settings(
        &self,
        actor: MeetingActor,
        command: SettingsChange,
        readiness: MeetingReadiness,
    ) -> AppResult<MeetingSettings>;
}

pub struct MeetingAdmission {
    store: Arc<dyn MeetingAdmissionStore>,
    policy: Arc<dyn MeetingEgressPolicy>,
    readiness: MeetingReadiness,
    inspection: Option<Arc<dyn super::in_person::AudioInspection>>,
}

impl MeetingAdmission {
    pub fn new(
        store: Arc<dyn MeetingAdmissionStore>,
        policy: Arc<dyn MeetingEgressPolicy>,
        readiness: MeetingReadiness,
        inspection: Option<Arc<dyn super::in_person::AudioInspection>>,
    ) -> Self {
        Self {
            store,
            policy,
            readiness,
            inspection,
        }
    }

    pub async fn create(&self, mut command: AdmitMeeting) -> AppResult<MeetingAccepted> {
        command.target.validate()?;
        if command.key.is_nil() || !command.consent_confirmed {
            return Err(bad_request(
                "A request key and affirmative recording consent are required.",
            ));
        }
        command.title = command.title.trim().to_owned();
        if command.title.is_empty()
            || command.title.chars().count() > 512
            || command.title.chars().any(char::is_control)
        {
            return Err(bad_request("A bounded meeting title is required."));
        }
        let effect = match command.source {
            AdmissionSource::Bot(_) => MeetingEffect::Dispatch,
            AdmissionSource::Recording(mode) => {
                mode.validate()?;
                MeetingEffect::SpeechToText
            }
        };
        allow_effect(self.policy.as_ref(), command.actor.company, effect).await?;
        if matches!(
            command.source,
            AdmissionSource::Recording(RecordingMode::File { .. })
        ) {
            if let Some(replayed) = self.store.preflight_file(&command, self.readiness).await? {
                return Ok(replayed);
            }
            allow_effect(
                self.policy.as_ref(),
                command.actor.company,
                MeetingEffect::InspectAudio,
            )
            .await?;
            let inspection = self.inspection.as_ref().ok_or_else(|| {
                AppError::ServiceUnavailable("File recording is unavailable.".into())
            })?;
            if !tokio::time::timeout(Duration::from_secs(8), inspection.available())
                .await
                .unwrap_or(false)
            {
                return Err(AppError::ServiceUnavailable(
                    "File recording is unavailable.".into(),
                ));
            }
        }
        self.store.create(command, self.readiness).await
    }

    pub async fn propose(&self, command: JoinCommand) -> AppResult<JoinConfirmation> {
        command.target.validate()?;
        if command.key.is_nil() {
            return Err(bad_request("A request key is required."));
        }
        self.store.propose(command, self.readiness).await
    }

    pub(crate) const fn readiness(&self) -> MeetingReadiness {
        self.readiness
    }

    pub async fn confirmation(&self, actor: MeetingActor, id: Uuid) -> AppResult<JoinConfirmation> {
        self.store.confirmation(actor, id).await
    }

    pub async fn confirm(
        &self,
        actor: MeetingActor,
        id: Uuid,
        consent: bool,
    ) -> AppResult<MeetingAccepted> {
        if !consent {
            return Err(bad_request("Affirmative recording consent is required."));
        }
        allow_effect(self.policy.as_ref(), actor.company, MeetingEffect::Dispatch).await?;
        self.store.confirm(actor, id, consent, self.readiness).await
    }

    /// Bind one target to a completed private meeting for the canonical publication worker.
    pub async fn share_completed(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
        target: MeetingTarget,
    ) -> AppResult<MeetingAccepted> {
        let target = target.validate()?;
        if target.channel_id.is_none() {
            return Err(bad_request("Sharing a meeting requires a Desk or Room."));
        }
        self.store.share_completed(actor, meeting, target).await
    }

    pub async fn leave(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<MeetingAccepted> {
        self.store.leave(actor, meeting).await
    }

    pub async fn settings(&self, actor: MeetingActor) -> AppResult<MeetingSettings> {
        self.store.settings(actor, self.readiness).await
    }

    pub async fn change_settings(
        &self,
        actor: MeetingActor,
        mut change: SettingsChange,
    ) -> AppResult<MeetingSettings> {
        change.default_bot_display_name = change.default_bot_display_name.trim().to_owned();
        if !(1..=100).contains(&change.max_concurrent_meetings)
            || !(1..=240).contains(&change.max_meeting_duration_minutes)
            || change.default_bot_display_name.is_empty()
            || change.default_bot_display_name.chars().count() > 100
            || change
                .default_bot_display_name
                .chars()
                .any(char::is_control)
            || (!change.enabled && (change.remote_enabled || change.in_person_enabled))
        {
            return Err(bad_request(
                "The meeting settings are outside supported limits.",
            ));
        }
        if change.remote_enabled {
            allow_effect(self.policy.as_ref(), actor.company, MeetingEffect::Dispatch).await?;
        }
        if change.in_person_enabled {
            allow_effect(
                self.policy.as_ref(),
                actor.company,
                MeetingEffect::SpeechToText,
            )
            .await?;
        }
        self.store
            .change_settings(actor, change, self.readiness)
            .await
    }
}

pub(crate) fn bad_request(message: &'static str) -> AppError {
    AppError::BadRequest(message.into())
}

pub(crate) async fn allow_effect(
    policy: &dyn MeetingEgressPolicy,
    company: CompanyId,
    effect: MeetingEffect,
) -> AppResult<()> {
    match tokio::time::timeout(Duration::from_secs(2), policy.allows(company, effect)).await {
        Ok(Ok(true)) => Ok(()),
        Ok(Ok(false)) => Err(AppError::Forbidden(
            "Meeting policy does not allow this action.".into(),
        )),
        _ => Err(AppError::ServiceUnavailable(
            "Meeting policy is unavailable.".into(),
        )),
    }
}

#[derive(Debug, Clone, Copy)]
pub struct DispatchClaim {
    pub meeting: ScopedMeeting,
    pub generation: i64,
    pub lease: ExecutionLease<MeetingJobId>,
}

pub struct ArmedDispatch {
    pub account: ProviderAccount,
    pub request: DispatchBotRequest,
    pub capture_deadline: DateTime<Utc>,
    pub settings_revision: i64,
}

#[async_trait]
pub trait MeetingDispatchStore: Send + Sync {
    async fn claim_dispatch(&self, worker: WorkerId) -> AppResult<Option<DispatchClaim>>;
    async fn claim_live(&self, claim: DispatchClaim) -> AppResult<bool>;
    async fn arm_dispatch(
        &self,
        claim: DispatchClaim,
        calendar: Option<super::calendar_sync::PrejoinProof>,
    ) -> AppResult<Option<ArmedDispatch>>;
    async fn allow_dispatch(&self, claim: DispatchClaim, armed: &ArmedDispatch) -> AppResult<bool>;
    async fn defer_dispatch(&self, claim: DispatchClaim, expired: bool) -> AppResult<()>;
    async fn observe_dispatch(
        &self,
        claim: DispatchClaim,
        armed: &ArmedDispatch,
        outcome: DispatchOutcome,
    ) -> AppResult<()>;
}

pub enum DispatchOutcome {
    Handle(ProviderSessionHandle),
    Unsent,
    Rejected,
    Unknown,
}

pub struct MeetingDispatchWorker {
    pub store: Arc<dyn MeetingDispatchStore>,
    pub providers: Arc<dyn MeetingProviderDirectory>,
    pub policy: Arc<dyn MeetingEgressPolicy>,
    pub calendar: Option<Arc<dyn super::calendar_sync::PrejoinCalendar>>,
    pub owner: WorkerId,
}

impl MeetingDispatchWorker {
    pub async fn step(&self) -> AppResult<bool> {
        let Some(claim) = self.store.claim_dispatch(self.owner).await? else {
            return Ok(false);
        };
        tokio::select! {
            result = self.perform(claim) => result?,
            result = self.wait_for_loss(claim) => result?,
        }
        Ok(true)
    }

    async fn perform(&self, claim: DispatchClaim) -> AppResult<()> {
        if allow_effect(
            self.policy.as_ref(),
            claim.meeting.company,
            MeetingEffect::Dispatch,
        )
        .await
        .is_err()
        {
            return self.store.defer_dispatch(claim, false).await;
        }
        let calendar = match &self.calendar {
            Some(calendar) => match calendar.prejoin(claim).await? {
                super::calendar_sync::Prejoin::Manual => None,
                super::calendar_sync::Prejoin::Verified(proof) => Some(proof),
                super::calendar_sync::Prejoin::Retry => {
                    return self.store.defer_dispatch(claim, false).await;
                }
                super::calendar_sync::Prejoin::Expired => {
                    return self.store.defer_dispatch(claim, true).await;
                }
            },
            None => None,
        };
        let Some(armed) = self.store.arm_dispatch(claim, calendar).await? else {
            return Ok(());
        };
        let permitted = allow_effect(
            self.policy.as_ref(),
            claim.meeting.company,
            MeetingEffect::Dispatch,
        )
        .await
        .is_ok()
            && self
                .store
                .allow_dispatch(claim, &armed)
                .await
                .unwrap_or(false);
        let provider = self.providers.provider(armed.account.kind);
        let outcome = match (permitted, provider) {
            (true, Some(provider)) => {
                let operation = async {
                    match provider.dispatch_bot(&armed.account, &armed.request).await {
                        Ok(handle) => DispatchOutcome::Handle(handle),
                        Err(ProviderError::CreateNotSent) => DispatchOutcome::Unsent,
                        Err(ProviderError::CreateRejected) => DispatchOutcome::Rejected,
                        Err(_) => DispatchOutcome::Unknown,
                    }
                };
                tokio::select! {
                    biased;
                    result = tokio::time::timeout(Duration::from_secs(30), operation) => result.unwrap_or(DispatchOutcome::Unknown),
                    _ = self.wait_for_send_invalidated(claim, &armed) => DispatchOutcome::Unknown,
                }
            }
            _ => DispatchOutcome::Unsent,
        };
        self.store.observe_dispatch(claim, &armed, outcome).await
    }

    async fn wait_for_send_invalidated(&self, claim: DispatchClaim, armed: &ArmedDispatch) {
        while self
            .store
            .allow_dispatch(claim, armed)
            .await
            .unwrap_or(false)
        {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn wait_for_loss(&self, claim: DispatchClaim) -> AppResult<()> {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if !self.store.claim_live(claim).await? {
                return Ok(());
            }
        }
    }

    pub async fn run(self: Arc<Self>, stop: CancellationToken) {
        super::run_worker(&stop, || self.step()).await;
    }
}
