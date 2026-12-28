//! Leased completion of provider transcripts and sealed in-person recordings.
use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use futures::future::try_join_all;
use secrecy::SecretString;
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, Semaphore};
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::transport::lease::{ExecutionLease, WorkerId},
    domain::workflow::CompanyId,
    entities::{
        meeting::{MeetingJobId, ScopedMeeting},
        value_objects::ObjectKey,
    },
};

use super::{
    in_person::{CHUNK_BYTES, CHUNK_COUNT, VerifiedChunk, detect_container},
    ports::{
        AudioContentType, MeetingEffect, MeetingEgressPolicy, MeetingObjectStorage,
        MeetingProviderDirectory, ProviderAccount, ProviderError, ProviderSessionHandle,
        STT_AUDIO_LIMIT, SpeechToTextProvider,
    },
    transcript::{
        self, ExportData, ExportDescriptor, ExportKind, TranscriptIdentity, TranscriptSummary,
    },
};

pub const RUN_BUDGET: Duration = Duration::from_secs(180);
const STORAGE_BUDGET: Duration = Duration::from_secs(8);
const RENEW_INTERVAL: Duration = Duration::from_secs(3);

#[derive(Clone, Copy)]
pub enum MediaAction {
    Retrieve,
    Transcribe,
}

impl MediaAction {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Retrieve => "retrieve_transcript",
            Self::Transcribe => "transcribe_audio",
        }
    }

    const fn effect(self) -> MeetingEffect {
        match self {
            Self::Retrieve => MeetingEffect::Retrieve,
            Self::Transcribe => MeetingEffect::SpeechToText,
        }
    }
}

#[derive(Clone, Copy)]
pub struct MediaClaim {
    pub meeting: ScopedMeeting,
    pub generation: i64,
    pub action: MediaAction,
    pub lease: ExecutionLease<MeetingJobId>,
}

#[derive(Clone, Copy)]
pub struct SttDestination {
    pub fingerprint: [u8; 32],
    pub max_bytes: usize,
}

pub struct SealedAudio {
    pub mime: AudioContentType,
    pub size: usize,
    pub chunks: Vec<VerifiedChunk>,
    pub retain: bool,
}

pub enum MediaInput {
    Remote {
        account: ProviderAccount,
        handle: ProviderSessionHandle,
    },
    Recording(SealedAudio),
}

pub struct MediaWork {
    pub identity: TranscriptIdentity,
    pub input: MediaInput,
}

#[derive(Clone, Copy)]
pub enum MediaFailure {
    Denied,
    Unavailable,
    Destination,
    Retry,
    Integrity,
    Invalid,
}

impl MediaFailure {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Denied => "media_policy_or_scope_refused",
            Self::Unavailable => "media_dependency_unavailable",
            Self::Destination => "stt_destination_changed",
            Self::Retry => "media_retry",
            Self::Integrity => "capture_integrity_failed",
            Self::Invalid => "transcript_invalid",
        }
    }

    pub const fn retryable(self) -> bool {
        matches!(self, Self::Unavailable | Self::Destination | Self::Retry)
    }
}

pub struct ExportEntry {
    pub id: Uuid,
    pub key: ObjectKey,
    pub descriptor: ExportDescriptor,
    pub settled: bool,
    pub upload: Option<SecretString>,
}

pub struct ExportCandidate {
    pub id: Uuid,
    pub entries: Vec<ExportEntry>,
}

/// One position in the database's least-recently-admitted company order.
#[derive(Clone, Copy)]
pub struct MediaClaimPosition {
    pub company: CompanyId,
    pub last_admitted_at: Option<DateTime<Utc>>,
}

#[async_trait]
pub trait MeetingMediaStore: Send + Sync {
    async fn claim_media(
        &self,
        worker: WorkerId,
        after: &mut Option<MediaClaimPosition>,
    ) -> AppResult<Option<MediaClaim>>;
    async fn renew_media(&self, claim: MediaClaim) -> AppResult<bool>;
    async fn prepare_media(
        &self,
        claim: MediaClaim,
        destination: Option<SttDestination>,
    ) -> AppResult<MediaWork>;
    async fn authorize_media(
        &self,
        claim: MediaClaim,
        destination: Option<SttDestination>,
        arm_send: bool,
    ) -> AppResult<()>;
    async fn observe_stt(&self, claim: MediaClaim) -> AppResult<()>;
    async fn fail_media(&self, claim: MediaClaim, failure: MediaFailure) -> AppResult<()>;
    async fn existing_export(&self, claim: MediaClaim) -> AppResult<Option<ExportCandidate>>;
    async fn reserve_export(
        &self,
        claim: MediaClaim,
        summary: &TranscriptSummary,
        entries: &[ExportDescriptor],
    ) -> AppResult<ExportCandidate>;
    async fn install_export_upload(
        &self,
        claim: MediaClaim,
        entry: &ExportEntry,
        upload: &SecretString,
    ) -> AppResult<()>;
    async fn verify_export(&self, claim: MediaClaim, entry: &ExportEntry) -> AppResult<()>;
    async fn commit_export(&self, claim: MediaClaim, candidate: Uuid) -> AppResult<()>;
}

pub struct MeetingMediaWorker {
    pub store: Arc<dyn MeetingMediaStore>,
    pub providers: Arc<dyn MeetingProviderDirectory>,
    pub storage: Arc<dyn MeetingObjectStorage>,
    pub stt: Option<Arc<dyn SpeechToTextProvider>>,
    pub policy: Arc<dyn MeetingEgressPolicy>,
    permits: Semaphore,
    scan_position: Mutex<Option<MediaClaimPosition>>,
}

impl MeetingMediaWorker {
    pub fn new(
        store: Arc<dyn MeetingMediaStore>,
        providers: Arc<dyn MeetingProviderDirectory>,
        storage: Arc<dyn MeetingObjectStorage>,
        stt: Option<Arc<dyn SpeechToTextProvider>>,
        policy: Arc<dyn MeetingEgressPolicy>,
    ) -> Self {
        Self {
            store,
            providers,
            storage,
            stt,
            policy,
            permits: Semaphore::new(2),
            scan_position: Mutex::new(None),
        }
    }

    pub async fn run(&self, stop: tokio_util::sync::CancellationToken) {
        tokio::join!(self.run_lane(&stop), self.run_lane(&stop));
    }

    async fn run_lane(&self, stop: &tokio_util::sync::CancellationToken) {
        let owner = WorkerId::random();
        loop {
            let progress = tokio::select! {
                biased;
                _ = stop.cancelled() => return,
                result = self.step(owner) => match result {
                    Ok(progress) => progress,
                    Err(_) => {
                        tracing::warn!("Meeting media worker could not advance its durable work");
                        false
                    }
                },
            };
            let delay = if progress {
                Duration::from_millis(25)
            } else {
                Duration::from_secs(2)
            };
            tokio::select! {
                _ = stop.cancelled() => return,
                _ = tokio::time::sleep(delay) => {},
            }
        }
    }

    pub async fn step(&self, owner: WorkerId) -> AppResult<bool> {
        let Ok(_permit) = self.permits.try_acquire() else {
            return Ok(false);
        };
        let claim = {
            let mut position = self.scan_position.lock().await;
            self.store.claim_media(owner, &mut position).await?
        };
        let Some(claim) = claim else {
            return Ok(false);
        };
        let outcome = tokio::select! {
            biased;
            result = self.wait_for_loss(claim) => {
                result?;
                return Ok(true);
            },
            result = tokio::time::timeout(RUN_BUDGET, self.process(claim)) => {
                result.unwrap_or(Err(MediaFailure::Retry))
            }
        };
        if let Err(failure) = outcome {
            self.store.fail_media(claim, failure).await?;
        }
        Ok(true)
    }

    async fn wait_for_loss(&self, claim: MediaClaim) -> AppResult<()> {
        loop {
            tokio::time::sleep(RENEW_INTERVAL).await;
            if !self.store.renew_media(claim).await? {
                return Ok(());
            }
        }
    }

    fn destination(&self, action: MediaAction) -> Result<Option<SttDestination>, MediaFailure> {
        match action {
            MediaAction::Retrieve => Ok(None),
            MediaAction::Transcribe => self
                .stt
                .as_ref()
                .map(|driver| {
                    Some(SttDestination {
                        fingerprint: driver.destination_fingerprint(),
                        max_bytes: driver.max_audio_bytes().min(STT_AUDIO_LIMIT),
                    })
                })
                .ok_or(MediaFailure::Unavailable),
        }
    }

    async fn process(&self, claim: MediaClaim) -> Result<(), MediaFailure> {
        self.check_policy(claim).await?;
        let destination = self.destination(claim.action)?;
        let work = self
            .store
            .prepare_media(claim, destination)
            .await
            .map_err(classify_app)?;
        if let Some(candidate) = self
            .store
            .existing_export(claim)
            .await
            .map_err(classify_app)?
            && self.recover_export(claim, &candidate).await?
        {
            self.check_policy(claim).await?;
            return self
                .store
                .commit_export(claim, candidate.id)
                .await
                .map_err(classify_app);
        }
        let (transcript, retained) = match work.input {
            MediaInput::Remote { account, handle } => {
                let provider = self
                    .providers
                    .provider(account.kind)
                    .ok_or(MediaFailure::Unavailable)?;
                self.store
                    .authorize_media(claim, None, false)
                    .await
                    .map_err(classify_app)?;
                self.check_policy(claim).await?;
                (
                    provider
                        .fetch_transcript(&account, handle)
                        .await
                        .map_err(classify_provider)?,
                    None,
                )
            }
            MediaInput::Recording(input) => self.transcribe(claim, destination, input).await?,
        };
        let transcript =
            transcript::export(work.identity, transcript).map_err(classify_provider)?;
        let mut documents = Vec::from(transcript.documents);
        documents.extend(retained);
        let entries = documents
            .iter()
            .map(ExportData::descriptor)
            .collect::<Vec<_>>();
        self.check_policy(claim).await?;
        let candidate = self
            .store
            .reserve_export(claim, &transcript.summary, &entries)
            .await
            .map_err(classify_app)?;
        for document in documents {
            let entry = candidate
                .entries
                .iter()
                .find(|entry| entry.descriptor.kind == document.kind)
                .ok_or(MediaFailure::Integrity)?;
            self.send_export(claim, entry, document).await?;
        }
        self.check_policy(claim).await?;
        self.store
            .commit_export(claim, candidate.id)
            .await
            .map_err(classify_app)
    }

    async fn transcribe(
        &self,
        claim: MediaClaim,
        destination: Option<SttDestination>,
        input: SealedAudio,
    ) -> Result<(super::ports::DiarizedTranscript, Option<ExportData>), MediaFailure> {
        let driver = self.stt.as_ref().ok_or(MediaFailure::Unavailable)?;
        self.check_policy(claim).await?;
        let audio = read_sealed_audio(self.storage.as_ref(), &input).await?;
        self.store
            .authorize_media(claim, destination, false)
            .await
            .map_err(classify_app)?;
        self.check_policy(claim).await?;
        self.store
            .authorize_media(claim, destination, true)
            .await
            .map_err(classify_app)?;
        let result = driver.transcribe(audio.clone(), input.mime, None).await;
        if !matches!(
            result,
            Err(ProviderError::OutcomeUnknown | ProviderError::Retryable { .. })
        ) {
            self.store.observe_stt(claim).await.map_err(classify_app)?;
        }
        let transcript = result.map_err(classify_provider)?;
        let retained = input.retain.then(|| ExportData {
            kind: ExportKind::Audio,
            mime: input.mime.mime_and_extension().0.into(),
            bytes: audio,
        });
        Ok((transcript, retained))
    }

    async fn check_policy(&self, claim: MediaClaim) -> Result<(), MediaFailure> {
        match self
            .policy
            .allows(claim.meeting.company, claim.action.effect())
            .await
        {
            Ok(true) => Ok(()),
            Ok(false) => Err(MediaFailure::Denied),
            Err(_) => Err(MediaFailure::Unavailable),
        }
    }

    async fn recover_export(
        &self,
        claim: MediaClaim,
        candidate: &ExportCandidate,
    ) -> Result<bool, MediaFailure> {
        for entry in &candidate.entries {
            if !entry.settled && entry.upload.is_none() {
                return Ok(false);
            }
            match verify_private(self.storage.as_ref(), entry).await {
                Ok(_) => {}
                Err(MediaFailure::Retry | MediaFailure::Integrity) => return Ok(false),
                Err(failure) => return Err(failure),
            }
            if let Some(upload) = &entry.upload {
                storage_action(self.storage.fence_capture_upload(&entry.key, upload)).await?;
            }
            self.store
                .verify_export(claim, entry)
                .await
                .map_err(classify_app)?;
        }
        Ok(true)
    }

    async fn send_export(
        &self,
        claim: MediaClaim,
        entry: &ExportEntry,
        document: ExportData,
    ) -> Result<(), MediaFailure> {
        let upload = storage_action(
            self.storage
                .begin_capture_upload(&entry.key, &document.mime),
        )
        .await?;
        self.store
            .install_export_upload(claim, entry, &upload)
            .await
            .map_err(classify_app)?;
        storage_action(self.storage.upload_capture_bytes(
            &entry.key,
            &upload,
            document.bytes.to_vec(),
        ))
        .await?;
        verify_private(self.storage.as_ref(), entry).await?;
        self.store
            .verify_export(claim, entry)
            .await
            .map_err(classify_app)
    }
}

pub async fn read_sealed_audio(
    storage: &dyn MeetingObjectStorage,
    input: &SealedAudio,
) -> Result<Bytes, MediaFailure> {
    if !(1..=STT_AUDIO_LIMIT).contains(&input.size)
        || input.chunks.is_empty()
        || input.chunks.len() > CHUNK_COUNT as usize
        || input
            .chunks
            .iter()
            .any(|chunk| !(1..=CHUNK_BYTES).contains(&chunk.bytes))
        || input.chunks.iter().map(|chunk| chunk.bytes).sum::<usize>() != input.size
    {
        return Err(MediaFailure::Integrity);
    }
    let mut audio = Vec::with_capacity(input.size);
    for batch in input.chunks.chunks(4) {
        let reads: Vec<futures::future::BoxFuture<'_, Result<Vec<u8>, MediaFailure>>> = batch
            .iter()
            .map(|chunk| Box::pin(read_chunk(storage, input.mime, chunk)) as _)
            .collect();
        for chunk in try_join_all(reads).await? {
            audio.extend(chunk);
        }
    }
    if detect_container(&audio) != Some(input.mime) {
        return Err(MediaFailure::Integrity);
    }
    Ok(audio.into())
}

async fn read_chunk(
    storage: &dyn MeetingObjectStorage,
    mime: AudioContentType,
    chunk: &VerifiedChunk,
) -> Result<Vec<u8>, MediaFailure> {
    let saved = bounded_read(storage, &chunk.key, chunk.bytes).await?;
    if saved.bytes.len() != chunk.bytes
        || saved.content_type.split(';').next() != Some(mime.mime_and_extension().0)
        || <[u8; 32]>::from(Sha256::digest(&saved.bytes)) != chunk.sha256
    {
        return Err(MediaFailure::Integrity);
    }
    Ok(saved.bytes)
}

pub async fn verify_private(
    storage: &dyn MeetingObjectStorage,
    entry: &ExportEntry,
) -> Result<Vec<u8>, MediaFailure> {
    let cap = if entry.descriptor.kind == ExportKind::Audio {
        STT_AUDIO_LIMIT
    } else {
        super::ports::MAX_TRANSCRIPT_BYTES
    };
    if !(1..=cap).contains(&entry.descriptor.size) {
        return Err(MediaFailure::Integrity);
    }
    let object = bounded_read(storage, &entry.key, entry.descriptor.size).await?;
    if object.bytes.len() != entry.descriptor.size
        || object.content_type.split(';').next() != entry.descriptor.mime.split(';').next()
        || <[u8; 32]>::from(Sha256::digest(&object.bytes)) != entry.descriptor.digest
    {
        return Err(MediaFailure::Integrity);
    }
    Ok(object.bytes)
}

async fn bounded_read(
    storage: &dyn MeetingObjectStorage,
    key: &ObjectKey,
    size: usize,
) -> Result<super::ports::PrivateMeetingObject, MediaFailure> {
    tokio::time::timeout(STORAGE_BUDGET, storage.read(key, size))
        .await
        .map_err(|_| MediaFailure::Retry)?
        .map_err(|error| match error {
            AppError::BadRequest(_) => MediaFailure::Integrity,
            _ => MediaFailure::Retry,
        })
}

async fn storage_action<T>(action: impl Future<Output = AppResult<T>>) -> Result<T, MediaFailure> {
    tokio::time::timeout(STORAGE_BUDGET, action)
        .await
        .map_err(|_| MediaFailure::Retry)?
        .map_err(|_| MediaFailure::Retry)
}

fn classify_app(error: AppError) -> MediaFailure {
    match error {
        AppError::Forbidden(_) | AppError::NotFound(_) => MediaFailure::Denied,
        AppError::BadRequest(_) => MediaFailure::Integrity,
        AppError::Conflict(_) => MediaFailure::Destination,
        _ => MediaFailure::Retry,
    }
}

fn classify_provider(error: ProviderError) -> MediaFailure {
    match error {
        ProviderError::Retryable { .. }
        | ProviderError::OutcomeUnknown
        | ProviderError::NotFound => MediaFailure::Retry,
        ProviderError::Authentication => MediaFailure::Unavailable,
        _ => MediaFailure::Invalid,
    }
}

#[derive(Clone, Copy)]
pub struct ExportCleanupClaim {
    pub meeting: ScopedMeeting,
    pub generation: i64,
    pub lease: ExecutionLease<MeetingJobId>,
}

#[async_trait]
pub trait MeetingExportCleanupStore: Send + Sync {
    async fn claim_export_cleanup(&self, worker: WorkerId)
    -> AppResult<Option<ExportCleanupClaim>>;
    async fn export_cleanup_batch(&self, claim: ExportCleanupClaim) -> AppResult<Vec<ExportEntry>>;
    async fn settle_export_writer(
        &self,
        claim: ExportCleanupClaim,
        entry: &ExportEntry,
    ) -> AppResult<bool>;
    async fn settle_export_removal(
        &self,
        claim: ExportCleanupClaim,
        entry: &ExportEntry,
    ) -> AppResult<bool>;
    async fn finish_export_cleanup(
        &self,
        claim: ExportCleanupClaim,
        progress: bool,
    ) -> AppResult<()>;
}

pub struct MeetingExportCleanupWorker {
    pub store: Arc<dyn MeetingExportCleanupStore>,
    pub storage: Arc<dyn MeetingObjectStorage>,
    pub owner: WorkerId,
}

impl MeetingExportCleanupWorker {
    pub async fn run(&self, stop: tokio_util::sync::CancellationToken) {
        super::run_worker(&stop, || self.step()).await;
    }

    pub async fn step(&self) -> AppResult<bool> {
        let Some(claim) = self.store.claim_export_cleanup(self.owner).await? else {
            return Ok(false);
        };
        let mut progress = false;
        let result = self.clean(claim, &mut progress).await;
        self.store.finish_export_cleanup(claim, progress).await?;
        result?;
        Ok(true)
    }

    async fn clean(&self, claim: ExportCleanupClaim, progress: &mut bool) -> AppResult<()> {
        for entry in self.store.export_cleanup_batch(claim).await? {
            if let Some(upload) = &entry.upload
                && storage_action(self.storage.fence_capture_upload(&entry.key, upload))
                    .await
                    .is_err()
            {
                continue;
            }
            if !self.store.settle_export_writer(claim, &entry).await? {
                continue;
            }
            if storage_action(self.storage.delete(&entry.key))
                .await
                .is_ok()
            {
                *progress |= self.store.settle_export_removal(claim, &entry).await?;
            }
        }
        Ok(())
    }
}

#[async_trait]
pub trait MeetingAudioRecoveryStore: Send + Sync {
    async fn recovery_audio(
        &self,
        actor: super::dispatch::MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<SealedAudio>;
    async fn recovery_live(
        &self,
        actor: super::dispatch::MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<()>;
}

pub struct MeetingAudioRecovery {
    pub store: Arc<dyn MeetingAudioRecoveryStore>,
    pub storage: Arc<dyn MeetingObjectStorage>,
}

impl MeetingAudioRecovery {
    pub async fn read(
        &self,
        actor: super::dispatch::MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<(AudioContentType, Bytes)> {
        let input = self.store.recovery_audio(actor, meeting).await?;
        let result =
            tokio::time::timeout(RUN_BUDGET, read_sealed_audio(self.storage.as_ref(), &input))
                .await;
        self.store.recovery_live(actor, meeting).await?;
        let audio = result
            .ok()
            .and_then(Result::ok)
            .ok_or_else(|| AppError::NotFound("Verified meeting audio is unavailable.".into()))?;
        Ok((input.mime, audio))
    }
}
