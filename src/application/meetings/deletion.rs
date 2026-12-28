use std::sync::Arc;

use async_trait::async_trait;
use secrecy::SecretString;
use serde::Serialize;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    app_error::AppResult,
    application::transport::lease::{ExecutionLease, WorkerId},
    domain::workflow::CompanyId,
    entities::{
        meeting::{MeetingJobId, ScopedMeeting},
        value_objects::ObjectKey,
    },
};

use super::{dispatch::MeetingActor, ports::MeetingObjectStorage};

#[derive(Clone, Copy, Serialize)]
pub struct DeletionReceipt {
    pub id: Uuid,
    pub status: DeletionStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeletionStatus {
    Pending,
    AttentionRequired,
    Deleted,
}

#[derive(Clone, Copy)]
pub struct ErasureClaim {
    pub meeting: ScopedMeeting,
    pub generation: i64,
    pub lease: ExecutionLease<MeetingJobId>,
}

pub struct ErasureWriter {
    pub id: Uuid,
    pub execution: Uuid,
    pub key: ObjectKey,
    pub capability: SecretString,
}

#[derive(Clone, Copy)]
pub struct MemoryErasureScope {
    pub company: CompanyId,
    pub tenant: Uuid,
    pub provisioner: Uuid,
    pub meeting: Uuid,
}

#[async_trait]
pub trait ErasureMemory: Send + Sync {
    async fn erase(&self, scope: MemoryErasureScope) -> AppResult<bool>;
}

#[async_trait]
pub trait MeetingDeletionStore: Send + Sync {
    async fn request(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
    ) -> AppResult<DeletionReceipt>;
    async fn status(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
        operation: Uuid,
    ) -> AppResult<DeletionReceipt>;
    async fn reap(&self, owner: WorkerId) -> AppResult<bool>;
    async fn claim_erasure(&self, owner: WorkerId) -> AppResult<Option<ErasureClaim>>;
    async fn erasure_live(&self, claim: ErasureClaim) -> AppResult<bool>;
    async fn erasure_writers(&self, claim: ErasureClaim) -> AppResult<Vec<ErasureWriter>>;
    async fn record_writer_fenced(
        &self,
        claim: ErasureClaim,
        writer: ErasureWriter,
    ) -> AppResult<bool>;
    async fn erasure_keys(&self, claim: ErasureClaim) -> AppResult<Vec<ObjectKey>>;
    async fn record_key_erased(&self, claim: ErasureClaim, key: &ObjectKey) -> AppResult<bool>;
    async fn erasure_memory(&self, claim: ErasureClaim) -> AppResult<Option<MemoryErasureScope>>;
    async fn record_memory_erased(
        &self,
        claim: ErasureClaim,
        scope: MemoryErasureScope,
    ) -> AppResult<bool>;
    async fn defer_memory_erasure(&self, claim: ErasureClaim) -> AppResult<()>;
    async fn finish_erasure(&self, claim: ErasureClaim, progressed: bool) -> AppResult<bool>;
}

pub struct MeetingDeletion {
    pub store: Arc<dyn MeetingDeletionStore>,
}

pub struct MeetingErasureWorker {
    pub store: Arc<dyn MeetingDeletionStore>,
    pub storage: Option<Arc<dyn MeetingObjectStorage>>,
    pub memory: Option<Arc<dyn ErasureMemory>>,
    pub owner: WorkerId,
}

impl MeetingErasureWorker {
    pub async fn run(&self, stop: CancellationToken) {
        super::run_worker(&stop, || self.step()).await;
    }

    pub async fn step(&self) -> AppResult<bool> {
        let swept = match self.store.reap(self.owner).await {
            Ok(swept) => swept,
            Err(error) => {
                tracing::warn!(error = %error, "Meeting retention sweep failed");
                false
            }
        };
        let Some(claim) = self.store.claim_erasure(self.owner).await? else {
            return Ok(swept);
        };
        let progress = tokio::select! {
            biased;
            result=self.wait_for_loss(claim)=> {
                result?;
                return Ok(swept);
            }
            result=self.erase(claim)=> result.unwrap_or(false),
        };
        let done = self.store.finish_erasure(claim, progress).await?;
        Ok(done || progress || swept)
    }

    async fn wait_for_loss(&self, claim: ErasureClaim) -> AppResult<()> {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            if !self.store.erasure_live(claim).await? {
                return Ok(());
            }
        }
    }

    async fn erase(&self, claim: ErasureClaim) -> AppResult<bool> {
        let mut progressed = false;
        if let Some(storage) = self.storage.as_deref() {
            let writers = self.store.erasure_writers(claim).await.unwrap_or_default();
            let keys = self.store.erasure_keys(claim).await.unwrap_or_default();
            let effects = writers.into_iter().map(|writer| async move {
                storage
                    .fence_capture_upload(&writer.key, &writer.capability)
                    .await?;
                self.store.record_writer_fenced(claim, writer).await
            });
            for result in futures::future::join_all(effects).await {
                progressed |= result.unwrap_or(false);
            }
            let effects = keys.into_iter().map(|key| async move {
                storage.delete(&key).await?;
                self.store.record_key_erased(claim, &key).await
            });
            for result in futures::future::join_all(effects).await {
                progressed |= result.unwrap_or(false);
            }
        }
        if let Some(scope) = self.store.erasure_memory(claim).await?
            && let Some(memory) = self.memory.as_deref()
        {
            match memory.erase(scope).await {
                Ok(true) => progressed |= self.store.record_memory_erased(claim, scope).await?,
                Ok(false) => self.store.defer_memory_erasure(claim).await?,
                Err(error) => tracing::warn!(error = %error, "Meeting memory cleanup failed"),
            }
        }
        Ok(progressed)
    }
}
