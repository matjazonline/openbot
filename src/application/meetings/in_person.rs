use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use secrecy::SecretString;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::transport::lease::{ExecutionLease, WorkerId},
    entities::{
        meeting::{MeetingJobId, ScopedMeeting},
        value_objects::ObjectKey,
    },
};

use super::{
    dispatch::{MeetingAccepted, MeetingActor, allow_effect, bad_request},
    ports::{
        AudioContentType, MeetingEffect, MeetingEgressPolicy, MeetingObjectStorage, STT_AUDIO_LIMIT,
    },
};

pub const CHUNK_BYTES: usize = 1024 * 1024;
pub const CHUNK_COUNT: u32 = 4096;

#[derive(Clone, Copy)]
pub struct UploadTarget {
    pub actor: MeetingActor,
    pub meeting: ScopedMeeting,
    pub sequence: u32,
}

#[derive(Clone)]
pub struct ChunkWrite {
    pub target: UploadTarget,
    pub generation: i64,
    pub id: Uuid,
    pub execution: Uuid,
    pub deadline: DateTime<Utc>,
    pub key: ObjectKey,
    pub mime: AudioContentType,
    pub bytes: usize,
    pub digest: [u8; 32],
    pub repair: bool,
}

pub enum ChunkClaim {
    Verified,
    Pending,
    Write(ChunkWrite),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct ChunkAccepted {
    pub sequence: u32,
    pub replay: bool,
}

#[derive(Debug, Clone, Copy, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FinishRecording {
    pub last_sequence: u32,
    pub total_bytes: usize,
}

#[derive(Debug, Clone, Copy)]
pub enum RecordingJobKind {
    Inspect,
    Purge,
    FenceUploads,
}

#[derive(Debug, Clone, Copy)]
pub struct RecordingJob {
    pub lease: ExecutionLease<MeetingJobId>,
    pub meeting: ScopedMeeting,
    pub generation: i64,
    pub kind: RecordingJobKind,
}

pub struct CaptureUploadObligation {
    pub id: Uuid,
    pub execution: Uuid,
    pub key: ObjectKey,
    pub session: SecretString,
}

pub struct VerifiedChunk {
    pub key: ObjectKey,
    pub bytes: usize,
    pub sha256: [u8; 32],
}

pub struct InspectionWork {
    pub chunks: Vec<VerifiedChunk>,
    pub mime: AudioContentType,
    pub maximum_ms: u64,
}

pub enum FinishPrecheck {
    Receipt,
    Direct,
    Inspect,
}

pub enum InspectionResult {
    Duration(u64),
    Rejected,
    Retry,
}

/// This capability is supplied only by the approved STT service and has no independent locator.
#[async_trait]
pub trait AudioInspection: Send + Sync {
    fn destination(&self) -> [u8; 32];
    async fn available(&self) -> bool;
    async fn duration_ms(&self, audio: Vec<u8>, mime: AudioContentType) -> AppResult<u64>;
}

#[derive(Clone, Copy)]
pub struct AbandonedRecording {
    pub meeting: ScopedMeeting,
    pub file: bool,
}

#[async_trait]
pub trait MeetingRecordingStore: Send + Sync {
    async fn preflight(&self, target: UploadTarget) -> AppResult<()>;
    async fn reserve(
        &self,
        target: UploadTarget,
        bytes: usize,
        digest: [u8; 32],
        container: Option<AudioContentType>,
    ) -> AppResult<ChunkClaim>;
    async fn install_upload_session(
        &self,
        write: &ChunkWrite,
        session: &SecretString,
    ) -> AppResult<bool>;
    async fn settle_unstarted(&self, write: &ChunkWrite) -> AppResult<()>;
    async fn write_acknowledged(&self, write: &ChunkWrite) -> AppResult<()>;
    async fn chunk_live(&self, write: &ChunkWrite) -> AppResult<bool>;
    async fn seal_chunk(&self, write: &ChunkWrite, verified: &[u8]) -> AppResult<bool>;
    async fn finish(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
        expected: FinishRecording,
    ) -> AppResult<MeetingAccepted>;
    async fn cancel(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<MeetingAccepted>;
    async fn finish_precheck(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<FinishPrecheck>;
    async fn abandoned_recording(&self) -> AppResult<Option<AbandonedRecording>>;
    async fn sweep_recording(
        &self,
        owner: WorkerId,
        candidate: AbandonedRecording,
        allowed: bool,
    ) -> AppResult<bool>;
    async fn inspection_access(&self, job: RecordingJob) -> AppResult<bool>;
    async fn claim_recording_job(&self, owner: WorkerId) -> AppResult<Option<RecordingJob>>;
    async fn recording_job_live(&self, job: RecordingJob) -> AppResult<bool>;
    async fn inspection_work(
        &self,
        job: RecordingJob,
        destination: [u8; 32],
    ) -> AppResult<Option<InspectionWork>>;
    async fn finish_inspection(&self, job: RecordingJob, result: InspectionResult)
    -> AppResult<()>;
    async fn purge_uploads(&self, job: RecordingJob) -> AppResult<Vec<CaptureUploadObligation>>;
    async fn record_fenced_upload(
        &self,
        job: RecordingJob,
        upload: CaptureUploadObligation,
    ) -> AppResult<()>;
    async fn purge_keys(&self, job: RecordingJob) -> AppResult<Vec<ObjectKey>>;
    async fn record_purged(&self, job: RecordingJob, key: &ObjectKey) -> AppResult<()>;
    async fn finish_purge(&self, job: RecordingJob, made_progress: bool) -> AppResult<()>;
}

pub struct InPersonCapture {
    pub store: Arc<dyn MeetingRecordingStore>,
    pub storage: Option<Arc<dyn MeetingObjectStorage>>,
    pub policy: Arc<dyn MeetingEgressPolicy>,
}

impl InPersonCapture {
    pub async fn preflight(&self, target: UploadTarget) -> AppResult<()> {
        if target.sequence >= CHUNK_COUNT {
            return Err(bad_request("The recording chunk number is out of bounds."));
        }
        self.store.preflight(target).await
    }

    pub async fn upload(&self, target: UploadTarget, bytes: Vec<u8>) -> AppResult<ChunkAccepted> {
        if bytes.is_empty() || bytes.len() > CHUNK_BYTES {
            return Err(bad_request(
                "A recording chunk must contain at most 1 MiB and cannot be empty.",
            ));
        }
        let storage = self
            .storage
            .as_ref()
            .filter(|storage| storage.supports_capture_upload())
            .ok_or_else(unavailable)?;
        let mime = if target.sequence == 0 {
            Some(
                detect_container(&bytes)
                    .ok_or_else(|| bad_request("Unsupported audio container."))?,
            )
        } else {
            None
        };
        let sha256: [u8; 32] = Sha256::digest(&bytes).into();
        let write = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match self
                    .store
                    .reserve(target, bytes.len(), sha256, mime)
                    .await?
                {
                    ChunkClaim::Verified => return Ok::<_, AppError>(None),
                    ChunkClaim::Pending => tokio::time::sleep(Duration::from_millis(100)).await,
                    ChunkClaim::Write(write) => return Ok(Some(write)),
                }
            }
        })
        .await
        .map_err(|_| {
            AppError::Conflict("The same chunk is still being verified. Retry.".into())
        })??;
        let Some(write) = write else {
            return Ok(ChunkAccepted {
                sequence: target.sequence,
                replay: true,
            });
        };
        let verify = async {
            if !self.store.chunk_live(&write).await? {
                return Err(hidden());
            }
            if write.repair
                && let Ok(saved) = storage.read(&write.key, write.bytes).await
                && saved.bytes.len() == write.bytes
                && Sha256::digest(&saved.bytes).as_slice() == write.digest
            {
                self.store.settle_unstarted(&write).await?;
                if self.store.seal_chunk(&write, &saved.bytes).await? {
                    return Ok(ChunkAccepted {
                        sequence: target.sequence,
                        replay: true,
                    });
                }
                return Err(hidden());
            }
            let session = storage
                .begin_capture_upload(&write.key, write.mime.mime_and_extension().0)
                .await?;
            if !self.store.install_upload_session(&write, &session).await? {
                return Err(hidden());
            }
            storage
                .upload_capture_bytes(&write.key, &session, bytes)
                .await?;
            self.store.write_acknowledged(&write).await?;
            if !self.store.chunk_live(&write).await? {
                return Err(hidden());
            }
            let saved = storage.read(&write.key, write.bytes).await?;
            if !self.store.seal_chunk(&write, &saved.bytes).await? {
                return Err(hidden());
            }
            Ok(ChunkAccepted {
                sequence: target.sequence,
                replay: false,
            })
        };
        let result = tokio::select! {
            result = tokio::time::timeout(Duration::from_secs(25), verify) => result.unwrap_or_else(|_| Err(unavailable())),
            result = self.wait_for_chunk_fence(&write) => result.and_then(|()| Err(hidden())),
        };
        if result.is_err() {
            self.store.settle_unstarted(&write).await?;
        }
        result
    }

    async fn wait_for_chunk_fence(&self, write: &ChunkWrite) -> AppResult<()> {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if !self.store.chunk_live(write).await? {
                return Ok(());
            }
        }
    }

    pub async fn finish(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
        expected: FinishRecording,
    ) -> AppResult<MeetingAccepted> {
        if expected.last_sequence >= CHUNK_COUNT
            || !(1..=STT_AUDIO_LIMIT).contains(&expected.total_bytes)
        {
            return Err(bad_request(
                "The requested recording seal is outside supported bounds.",
            ));
        }
        let precheck = self.store.finish_precheck(actor, meeting).await?;
        if matches!(precheck, FinishPrecheck::Receipt) {
            return self.store.finish(actor, meeting, expected).await;
        }
        allow_effect(
            self.policy.as_ref(),
            actor.company,
            MeetingEffect::SpeechToText,
        )
        .await?;
        if matches!(precheck, FinishPrecheck::Inspect) {
            allow_effect(
                self.policy.as_ref(),
                actor.company,
                MeetingEffect::InspectAudio,
            )
            .await?;
        }
        self.store.finish(actor, meeting, expected).await
    }

    pub async fn cancel(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<MeetingAccepted> {
        self.store.cancel(actor, meeting).await
    }
}

fn hidden() -> AppError {
    AppError::NotFound("Meeting is unavailable.".into())
}

fn unavailable() -> AppError {
    AppError::ServiceUnavailable("Meeting audio storage is unavailable.".into())
}

pub(super) fn detect_container(bytes: &[u8]) -> Option<AudioContentType> {
    match bytes {
        [0x1a, 0x45, 0xdf, 0xa3, ..] => Some(AudioContentType::Webm),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'A',
            b'V',
            b'E',
            ..,
        ] => Some(AudioContentType::Wav),
        [b'O', b'g', b'g', b'S', 0, ..] => Some(AudioContentType::Ogg),
        [_, _, _, _, b'f', b't', b'y', b'p', a, b, c, d, ..]
            if matches!(
                [*a, *b, *c, *d],
                [b'M', b'4', b'A', b' ']
                    | [b'i', b's', b'o', b'm']
                    | [b'm', b'p', b'4', b'2']
                    | [b'm', b'p', b'4', b'1']
            ) =>
        {
            Some(AudioContentType::Mp4)
        }
        [b'I', b'D', b'3', version, _, _, a, b, c, d, ..]
            if (2..=4).contains(version) && [a, b, c, d].iter().all(|n| **n < 128) =>
        {
            Some(AudioContentType::Mp3)
        }
        [0xff, version, rate, _rest, ..]
            if version & 0xe0 == 0xe0
                && version & 0x06 == 0x02
                && version & 0x18 != 0x08
                && rate & 0x0c != 0x0c
                && (0x10..0xf0).contains(&(rate & 0xf0)) =>
        {
            Some(AudioContentType::Mp3)
        }
        _ => None,
    }
}

pub struct RecordingWorker {
    pub capture: Arc<InPersonCapture>,
    pub inspection: Option<Arc<dyn AudioInspection>>,
    pub owner: WorkerId,
}

impl RecordingWorker {
    pub async fn step(&self) -> AppResult<bool> {
        let swept = self.sweep_abandoned().await;
        let progressed = self.process_next().await;
        Ok(swept? | progressed?)
    }

    async fn sweep_abandoned(&self) -> AppResult<bool> {
        let Some(candidate) = self.capture.store.abandoned_recording().await? else {
            return Ok(false);
        };
        let company = candidate.meeting.company;
        let allowed = allow_effect(
            self.capture.policy.as_ref(),
            company,
            MeetingEffect::SpeechToText,
        )
        .await
        .is_ok()
            && (!candidate.file
                || allow_effect(
                    self.capture.policy.as_ref(),
                    company,
                    MeetingEffect::InspectAudio,
                )
                .await
                .is_ok());
        self.capture
            .store
            .sweep_recording(self.owner, candidate, allowed)
            .await
    }

    async fn process_next(&self) -> AppResult<bool> {
        let Some(job) = self.capture.store.claim_recording_job(self.owner).await? else {
            return Ok(false);
        };
        tokio::select! {
            result = tokio::time::timeout(Duration::from_secs(55), self.process(job)) => {
                result.map_err(|_| unavailable())??;
            },
            result = self.wait_for_loss(job) => result?,
        }
        Ok(true)
    }

    async fn process(&self, job: RecordingJob) -> AppResult<()> {
        match job.kind {
            RecordingJobKind::Inspect => {
                let result = tokio::time::timeout(Duration::from_secs(35), self.inspect(job)).await;
                let disposition = result
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or(InspectionResult::Retry);
                self.capture.store.finish_inspection(job, disposition).await
            }
            RecordingJobKind::Purge | RecordingJobKind::FenceUploads => {
                let mut made_progress = false;
                if let Some(storage) = &self.capture.storage {
                    for upload in self.capture.store.purge_uploads(job).await? {
                        if !self.capture.store.recording_job_live(job).await? {
                            return Ok(());
                        }
                        if let Ok(Ok(())) = tokio::time::timeout(
                            Duration::from_secs(5),
                            storage.fence_capture_upload(&upload.key, &upload.session),
                        )
                        .await
                        {
                            self.capture.store.record_fenced_upload(job, upload).await?;
                            made_progress = true;
                        }
                    }
                    for key in self.capture.store.purge_keys(job).await? {
                        if !self.capture.store.recording_job_live(job).await? {
                            return Ok(());
                        }
                        if let Ok(Ok(())) =
                            tokio::time::timeout(Duration::from_secs(5), storage.delete(&key)).await
                        {
                            self.capture.store.record_purged(job, &key).await?;
                            made_progress = true;
                        }
                    }
                }
                self.capture.store.finish_purge(job, made_progress).await
            }
        }
    }

    async fn inspect(&self, job: RecordingJob) -> AppResult<InspectionResult> {
        let Some(probe) = &self.inspection else {
            return Ok(InspectionResult::Rejected);
        };
        let storage = self.capture.storage.as_ref().ok_or_else(unavailable)?;
        if !self.capture.store.inspection_access(job).await? {
            return Ok(InspectionResult::Rejected);
        }
        allow_effect(
            self.capture.policy.as_ref(),
            job.meeting.company,
            MeetingEffect::InspectAudio,
        )
        .await?;
        let Some(work) = self
            .capture
            .store
            .inspection_work(job, probe.destination())
            .await?
        else {
            return Ok(InspectionResult::Rejected);
        };
        let mut audio = Vec::new();
        for chunk in work.chunks {
            if audio.len().saturating_add(chunk.bytes) > STT_AUDIO_LIMIT {
                return Ok(InspectionResult::Rejected);
            }
            allow_effect(
                self.capture.policy.as_ref(),
                job.meeting.company,
                MeetingEffect::InspectAudio,
            )
            .await?;
            if !self.capture.store.inspection_access(job).await? {
                return Ok(InspectionResult::Rejected);
            }
            let saved = storage.read(&chunk.key, chunk.bytes).await?;
            if saved.bytes.len() != chunk.bytes
                || <[u8; 32]>::from(Sha256::digest(&saved.bytes)) != chunk.sha256
            {
                return Ok(InspectionResult::Rejected);
            }
            audio.extend_from_slice(&saved.bytes);
        }
        allow_effect(
            self.capture.policy.as_ref(),
            job.meeting.company,
            MeetingEffect::InspectAudio,
        )
        .await?;
        if self
            .capture
            .store
            .inspection_work(job, probe.destination())
            .await?
            .is_none()
        {
            return Ok(InspectionResult::Rejected);
        }
        let duration = probe.duration_ms(audio, work.mime).await?;
        if duration == 0 || duration > work.maximum_ms {
            return Ok(InspectionResult::Rejected);
        }
        if allow_effect(
            self.capture.policy.as_ref(),
            job.meeting.company,
            MeetingEffect::SpeechToText,
        )
        .await
        .is_err()
            || !self.capture.store.inspection_access(job).await?
        {
            return Ok(InspectionResult::Rejected);
        }
        Ok(InspectionResult::Duration(duration))
    }

    async fn wait_for_loss(&self, job: RecordingJob) -> AppResult<()> {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if !self.capture.store.recording_job_live(job).await? {
                return Ok(());
            }
        }
    }

    pub async fn run(self: Arc<Self>, stop: CancellationToken) {
        super::run_worker(&stop, || self.step()).await;
    }
}
