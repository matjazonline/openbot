mod http;
mod recall;
mod self_hosted;
pub mod stt;
pub mod webhook;

use std::sync::Arc;

use async_trait::async_trait;

use crate::{
    adapters::storage::{BucketKind, FileStorage},
    app_error::AppResult,
    application::meetings::ports::{
        MeetingBotProvider, MeetingObjectStorage, MeetingProviderDirectory, MeetingProviderKind,
        PrivateMeetingObject,
    },
    entities::value_objects::ObjectKey,
};

pub use recall::ManagedMeetingApiDriver;
pub use self_hosted::SelfHostedCaptureDriver;

pub struct MeetingDrivers {
    pub managed: ManagedMeetingApiDriver,
    pub self_hosted: Option<SelfHostedCaptureDriver>,
}

impl MeetingProviderDirectory for MeetingDrivers {
    fn provider(&self, kind: MeetingProviderKind) -> Option<&dyn MeetingBotProvider> {
        match kind {
            MeetingProviderKind::Recall => Some(&self.managed),
            MeetingProviderKind::SelfHosted => self.self_hosted.as_ref().map(|driver| driver as _),
        }
    }
}

pub struct PrivateMeetingStorage(pub Arc<dyn FileStorage>);

#[async_trait]
impl MeetingObjectStorage for PrivateMeetingStorage {
    fn supports_capture_upload(&self) -> bool {
        self.0.supports_private_resumable_upload()
    }

    async fn begin_capture_upload(
        &self,
        key: &ObjectKey,
        mime: &str,
    ) -> AppResult<secrecy::SecretString> {
        self.0.begin_private_resumable_upload(key, mime).await
    }

    async fn upload_capture_bytes(
        &self,
        key: &ObjectKey,
        session: &secrecy::SecretString,
        bytes: Vec<u8>,
    ) -> AppResult<()> {
        self.0
            .put_private_resumable_upload(key, session, bytes)
            .await
    }

    async fn fence_capture_upload(
        &self,
        key: &ObjectKey,
        session: &secrecy::SecretString,
    ) -> AppResult<()> {
        self.0.fence_private_resumable_upload(key, session).await
    }

    async fn store(&self, key: &ObjectKey, mime: &str, bytes: Vec<u8>) -> AppResult<()> {
        self.0
            .store_object(BucketKind::Private, key, mime, bytes)
            .await
    }

    async fn read(&self, key: &ObjectKey, max_bytes: usize) -> AppResult<PrivateMeetingObject> {
        let object = self
            .0
            .read_object_bounded(BucketKind::Private, key, max_bytes)
            .await?;
        Ok(PrivateMeetingObject {
            content_type: object.content_type,
            bytes: object.bytes,
        })
    }

    async fn delete(&self, key: &ObjectKey) -> AppResult<()> {
        self.0.delete_object(BucketKind::Private, key).await
    }
}

#[cfg(test)]
pub(crate) mod tests;
