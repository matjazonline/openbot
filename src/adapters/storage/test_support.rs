//! A bucket that lives in memory, for the tests of everything that stores or serves a file.
//!
//! Shared rather than re-fabricated per test module, so "what does storage do when it fails" has
//! one answer, and a route test cannot accidentally assert against a fake that is kinder than the
//! real thing.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};

use async_trait::async_trait;
use secrecy::{ExposeSecret, SecretString};
use tokio::sync::Notify;
use uuid::Uuid;

use crate::{
    adapters::storage::{BucketKind, FileStorage, StoredObject},
    app_error::{AppError, AppResult},
    entities::{
        upload::ImageUpload,
        value_objects::{ObjectKey, ObjectUrl},
    },
};

/// One object as the fake kept it.
#[derive(Debug, Clone, PartialEq)]
pub struct FakeObject {
    pub bucket: BucketKind,
    pub key: ObjectKey,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

struct UploadSession {
    object: ObjectKey,
    mime: String,
    closed: bool,
}

#[derive(Default)]
pub struct StorageRequestBarrier {
    pub entered: Notify,
    pub resume: Notify,
}

/// A bucket that remembers what it was asked to store, and can be told to fail.
pub struct FakeStorage {
    /// What [`FileStorage::upload_image`] answers with.
    image_url: ObjectUrl,
    /// Whether every write and read fails, standing in for an unreachable bucket.
    broken: bool,
    stored: Mutex<Vec<FakeObject>>,
    capture_uploads: Mutex<HashMap<Uuid, UploadSession>>,
    capture_begin_barrier: Mutex<Option<Arc<StorageRequestBarrier>>>,
    capture_write_barrier: Mutex<Option<Arc<StorageRequestBarrier>>>,
    lost_acknowledgements: AtomicUsize,
    intermittent_deletes: AtomicUsize,
    intermittent_fences: AtomicUsize,
    reads: AtomicUsize,
    read_barrier: Mutex<Option<Arc<StorageRequestBarrier>>>,
}

impl FakeStorage {
    pub fn new() -> Self {
        Self {
            image_url: ObjectUrl::new("https://cdn.example.test/stored.png"),
            broken: false,
            stored: Mutex::new(Vec::new()),
            capture_uploads: Mutex::default(),
            capture_begin_barrier: Mutex::default(),
            capture_write_barrier: Mutex::default(),
            lost_acknowledgements: AtomicUsize::default(),
            intermittent_deletes: AtomicUsize::default(),
            intermittent_fences: AtomicUsize::default(),
            reads: AtomicUsize::default(),
            read_barrier: Mutex::default(),
        }
    }

    /// A bucket whose image uploads land at `url`.
    pub fn returning(url: &str) -> Self {
        Self {
            image_url: ObjectUrl::new(url),
            ..Self::new()
        }
    }

    /// A bucket that refuses everything.
    pub fn failing() -> Self {
        Self {
            broken: true,
            ..Self::new()
        }
    }

    /// Everything stored so far, in the order it was written.
    pub fn objects(&self) -> Vec<FakeObject> {
        self.stored
            .lock()
            .expect("no test panics holding this")
            .clone()
    }

    pub fn hold_next_capture_initialization(&self) -> Arc<StorageRequestBarrier> {
        let barrier = Arc::new(StorageRequestBarrier::default());
        *self.capture_begin_barrier.lock().unwrap() = Some(barrier.clone());
        barrier
    }

    pub fn hold_next_capture_write(&self) -> Arc<StorageRequestBarrier> {
        let barrier = Arc::new(StorageRequestBarrier::default());
        *self.capture_write_barrier.lock().unwrap() = Some(barrier.clone());
        barrier
    }

    pub fn lose_next_capture_acknowledgement(&self) {
        self.lost_acknowledgements.fetch_add(1, Ordering::SeqCst);
    }

    pub fn fail_next_delete(&self) {
        self.intermittent_deletes.fetch_add(1, Ordering::SeqCst);
    }

    pub fn fail_next_capture_fence(&self) {
        self.intermittent_fences.fetch_add(1, Ordering::SeqCst);
    }

    pub fn hold_next_read(&self) -> Arc<StorageRequestBarrier> {
        let barrier = Arc::new(StorageRequestBarrier::default());
        *self.read_barrier.lock().unwrap() = Some(barrier.clone());
        barrier
    }

    pub fn reads(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }

    fn refuse_if_broken(&self) -> AppResult<()> {
        if self.broken {
            return Err(AppError::Internal("bucket on fire".into()));
        }
        Ok(())
    }
}

impl Default for FakeStorage {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl FileStorage for FakeStorage {
    fn supports_private_resumable_upload(&self) -> bool {
        true
    }

    async fn begin_private_resumable_upload(
        &self,
        key: &ObjectKey,
        mime: &str,
    ) -> AppResult<SecretString> {
        self.refuse_if_broken()?;
        let barrier = self.capture_begin_barrier.lock().unwrap().take();
        if let Some(barrier) = barrier {
            barrier.entered.notify_one();
            barrier.resume.notified().await;
        }
        let id = Uuid::new_v4();
        self.capture_uploads.lock().unwrap().insert(
            id,
            UploadSession {
                object: key.clone(),
                mime: mime.into(),
                closed: false,
            },
        );
        Ok(SecretString::from(id.to_string()))
    }

    async fn put_private_resumable_upload(
        &self,
        key: &ObjectKey,
        session: &SecretString,
        bytes: Vec<u8>,
    ) -> AppResult<()> {
        self.refuse_if_broken()?;
        let id = Uuid::parse_str(session.expose_secret()).unwrap();
        let barrier = self.capture_write_barrier.lock().unwrap().take();
        if let Some(barrier) = barrier {
            barrier.entered.notify_one();
            barrier.resume.notified().await;
        }
        let mut uploads = self.capture_uploads.lock().unwrap();
        let session = uploads
            .get_mut(&id)
            .filter(|session| !session.closed && &session.object == key)
            .ok_or_else(super::resumable_upload_unavailable)?;
        let mut objects = self.stored.lock().unwrap();
        if objects
            .iter()
            .any(|object| object.bucket == BucketKind::Private && &object.key == key)
        {
            return Err(super::resumable_upload_unavailable());
        }
        session.closed = true;
        objects.push(FakeObject {
            bucket: BucketKind::Private,
            key: key.clone(),
            content_type: session.mime.clone(),
            bytes,
        });
        if self
            .lost_acknowledgements
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                count.checked_sub(1)
            })
            .is_ok()
        {
            return Err(super::resumable_upload_unavailable());
        }
        Ok(())
    }

    async fn fence_private_resumable_upload(
        &self,
        key: &ObjectKey,
        session: &SecretString,
    ) -> AppResult<()> {
        self.refuse_if_broken()?;
        if self
            .intermittent_fences
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                count.checked_sub(1)
            })
            .is_ok()
        {
            return Err(super::resumable_upload_unavailable());
        }
        let id = Uuid::parse_str(session.expose_secret()).unwrap();
        let mut uploads = self.capture_uploads.lock().unwrap();
        let session = uploads
            .get_mut(&id)
            .filter(|session| &session.object == key)
            .ok_or_else(super::resumable_upload_unavailable)?;
        session.closed = true;
        Ok(())
    }

    async fn upload_image(&self, key: &ObjectKey, image: &ImageUpload) -> AppResult<ObjectUrl> {
        self.store_object(
            BucketKind::Public,
            key,
            image.format().mime(),
            image.bytes().to_vec(),
        )
        .await?;

        Ok(self.image_url.clone())
    }

    async fn store_object(
        &self,
        bucket: BucketKind,
        key: &ObjectKey,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> AppResult<()> {
        self.refuse_if_broken()?;

        self.stored
            .lock()
            .expect("no test panics holding this")
            .push(FakeObject {
                bucket,
                key: key.clone(),
                content_type: content_type.to_string(),
                bytes,
            });

        Ok(())
    }

    async fn delete_object(&self, bucket: BucketKind, key: &ObjectKey) -> AppResult<()> {
        self.refuse_if_broken()?;
        if self
            .intermittent_deletes
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                count.checked_sub(1)
            })
            .is_ok()
        {
            return Err(AppError::Internal(
                "Intermittent test deletion failure".into(),
            ));
        }
        self.stored
            .lock()
            .expect("test storage")
            .retain(|object| object.bucket != bucket || &object.key != key);
        Ok(())
    }

    async fn read_object_bounded(
        &self,
        bucket: BucketKind,
        key: &ObjectKey,
        max_bytes: usize,
    ) -> AppResult<StoredObject> {
        self.refuse_if_broken()?;
        self.reads.fetch_add(1, Ordering::SeqCst);
        let result = {
            let objects = self.stored.lock().expect("test storage");
            let object = objects
                .iter()
                .rev()
                .find(|object| object.bucket == bucket && &object.key == key)
                .ok_or_else(|| AppError::NotFound("Missing object".into()))?;
            if object.bytes.len() > max_bytes {
                return Err(AppError::BadRequest(
                    "Stored object exceeds read limit".into(),
                ));
            }
            StoredObject {
                content_type: object.content_type.clone(),
                bytes: object.bytes.clone(),
            }
        };
        let barrier = self.read_barrier.lock().unwrap().take();
        if let Some(barrier) = barrier {
            barrier.entered.notify_one();
            barrier.resume.notified().await;
        }
        Ok(result)
    }

    async fn read_object(&self, bucket: BucketKind, key: &ObjectKey) -> AppResult<StoredObject> {
        self.refuse_if_broken()?;

        self.objects()
            .into_iter()
            .find(|object| object.bucket == bucket && &object.key == key)
            .map(|object| StoredObject {
                content_type: object.content_type,
                bytes: object.bytes,
            })
            .ok_or_else(|| AppError::NotFound(format!("No object at {key}")))
    }
}
