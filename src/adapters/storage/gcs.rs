//! Google Cloud Storage, reached with a service account key held in the environment.
//!
//! The key is a JSON file, and a JSON file does not survive an environment variable intact — so it
//! is carried base64-encoded (`GCS_SERVICE_ACCOUNT_JSON_BASE64`) and decoded once here, at
//! startup. A malformed or unreadable key fails the boot rather than the first upload: a
//! deployment that cannot store files should say so before it starts serving pages that offer to.
//!
//! Authentication is the two-legged OAuth flow Google documents for service accounts: sign a short
//! assertion with the account's RSA key, exchange it for an access token, and reuse that token
//! until it is nearly expired.

use std::time::Duration;

use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use chrono::{DateTime, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use reqwest::{Client, StatusCode};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use tracing::{debug, instrument};
use url::Url;

use super::resumable_upload_unavailable;

use crate::{
    adapters::storage::{BucketKind, FileStorage, StoredObject},
    app_error::{AppError, AppResult},
    entities::{
        upload::ImageUpload,
        value_objects::{ObjectKey, ObjectUrl},
    },
    infra::config::GcsConfig,
};

/// The narrowest scope that can write an object; the app never lists or administers a bucket.
const SCOPE: &str = "https://www.googleapis.com/auth/devstorage.read_write";

/// Google's own ceiling on a service-account assertion.
const ASSERTION_TTL_SECS: i64 = 3600;

/// How early a token is treated as expired, so an upload is never started with one that dies
/// in flight.
const EXPIRY_SKEW_SECS: i64 = 60;

/// An upload is a foreground request — someone is watching a spinner — so it fails rather than
/// hangs when the API does not answer.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Uploaded objects are named by a fresh UUID, so a given URL's bytes never change.
const OBJECT_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";

/// The parts of a service account key file this adapter uses.
///
/// `token_uri` is read from the file rather than hardcoded because that is where Google says the
/// tokens for *this* key are bought, and it differs for non-public deployments.
#[derive(Debug, Deserialize)]
struct ServiceAccountKey {
    client_email: String,
    private_key: String,
    private_key_id: Option<String>,
    #[serde(default = "default_token_uri")]
    token_uri: String,
}

fn default_token_uri() -> String {
    "https://oauth2.googleapis.com/token".to_string()
}

/// The assertion exchanged for an access token.
#[derive(Debug, Serialize)]
struct Assertion<'a> {
    iss: &'a str,
    scope: &'a str,
    aud: &'a str,
    exp: i64,
    iat: i64,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: i64,
}

/// A token and the moment it stops being usable.
#[derive(Debug, Clone)]
struct AccessToken {
    value: String,
    usable_until: DateTime<Utc>,
}

impl AccessToken {
    fn is_usable(&self) -> bool {
        Utc::now() < self.usable_until
    }
}

pub struct GcsFileStorage {
    bucket: String,
    /// The bucket nothing public may read; `None` when the deployment stores no attachments.
    private_bucket: Option<String>,
    /// What an object's URL is built from — the bucket's own public host, or a CDN in front of it.
    public_base_url: String,
    client_email: String,
    token_uri: String,
    signing_key: EncodingKey,
    header: Header,
    http: Client,
    capture_http: Client,
    #[cfg(test)]
    capture_peer: Option<Url>,
    /// The current access token, minted on the first upload and reused until it nearly expires.
    token: RwLock<Option<AccessToken>>,
}

fn gcs_http_client(timeout: Duration) -> Result<Client, reqwest::Error> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .build()
}

impl GcsFileStorage {
    /// Build the adapter from deploy configuration, decoding and parsing the key as we go.
    pub fn from_config(config: &GcsConfig) -> anyhow::Result<Self> {
        let key = decode_service_account_key(&config.service_account_json_base64)?;

        let signing_key = EncodingKey::from_rsa_pem(key.private_key.as_bytes()).map_err(|err| {
            anyhow::anyhow!("GCS_SERVICE_ACCOUNT_JSON_BASE64 has an unusable private_key: {err}")
        })?;

        let mut header = Header::new(Algorithm::RS256);
        header.kid = key.private_key_id.clone();

        let http = gcs_http_client(REQUEST_TIMEOUT)?;
        let capture_http = gcs_http_client(Duration::from_secs(8))?;

        Ok(Self {
            public_base_url: config.public_base_url(),
            bucket: config.bucket.clone(),
            private_bucket: config.attachments_bucket.clone(),
            client_email: key.client_email,
            token_uri: key.token_uri,
            signing_key,
            header,
            http,
            capture_http,
            #[cfg(test)]
            capture_peer: None,
            token: RwLock::new(None),
        })
    }

    /// A usable access token, minted only when the one we hold is gone or nearly expired.
    async fn access_token(&self) -> AppResult<String> {
        if let Some(token) = self.token.read().await.as_ref()
            && token.is_usable()
        {
            return Ok(token.value.clone());
        }

        let mut cached = self.token.write().await;

        // Another request may have minted one while this one waited for the write lock.
        if let Some(token) = cached.as_ref()
            && token.is_usable()
        {
            return Ok(token.value.clone());
        }

        let minted = self.mint_access_token().await?;
        let value = minted.value.clone();
        *cached = Some(minted);

        Ok(value)
    }

    /// Sign an assertion for this service account and exchange it for an access token.
    async fn mint_access_token(&self) -> AppResult<AccessToken> {
        let issued_at = Utc::now();
        let assertion = Assertion {
            iss: &self.client_email,
            scope: SCOPE,
            aud: &self.token_uri,
            iat: issued_at.timestamp(),
            exp: issued_at.timestamp() + ASSERTION_TTL_SECS,
        };

        let signed =
            jsonwebtoken::encode(&self.header, &assertion, &self.signing_key).map_err(|err| {
                AppError::Internal(format!("Failed to sign the GCS assertion: {err}"))
            })?;

        let response = self
            .http
            .post(&self.token_uri)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                ("assertion", &signed),
            ])
            .send()
            .await
            .map_err(|err| AppError::Internal(format!("GCS token request failed: {err}")))?;

        let response = require_success(response, "GCS token request").await?;

        let token: TokenResponse = response
            .json()
            .await
            .map_err(|err| AppError::Internal(format!("Unreadable GCS token response: {err}")))?;

        debug!(expires_in = token.expires_in, "Minted a GCS access token");

        Ok(AccessToken {
            value: token.access_token,
            usable_until: issued_at
                + chrono::Duration::seconds((token.expires_in - EXPIRY_SKEW_SECS).max(0)),
        })
    }
}

impl GcsFileStorage {
    /// Which bucket a [`BucketKind`] names on this deployment.
    ///
    /// A private bucket that was never configured is an error rather than a fallback to the public
    /// one: storing an attachment where anyone could read it is the one outcome worth refusing.
    fn bucket_for(&self, kind: BucketKind) -> AppResult<&str> {
        match kind {
            BucketKind::Public => Ok(&self.bucket),
            BucketKind::Private => self.private_bucket.as_deref().ok_or_else(|| {
                AppError::Internal(
                    "No private bucket is configured (GCS_ATTACHMENTS_BUCKET_PRIVATE), so there is \
                     nowhere to keep this that is not public"
                        .to_string(),
                )
            }),
        }
    }

    async fn send_capture(
        &self,
        outgoing: reqwest::RequestBuilder,
    ) -> AppResult<reqwest::Response> {
        let request = outgoing
            .build()
            .map_err(|_| resumable_upload_unavailable())?;
        #[cfg(test)]
        let request = self.route_capture_fixture(request)?;
        self.capture_http
            .execute(request)
            .await
            .map_err(|_| resumable_upload_unavailable())
    }

    #[cfg(test)]
    fn route_capture_fixture(&self, mut request: reqwest::Request) -> AppResult<reqwest::Request> {
        if let Some(peer) = &self.capture_peer {
            let url = request.url();
            let mut target = peer
                .join(url.path())
                .map_err(|_| resumable_upload_unavailable())?;
            target.set_query(url.query());
            *request.url_mut() = target;
        }
        Ok(request)
    }

    /// One media upload, whichever bucket it is going to.
    async fn upload(
        &self,
        bucket: &str,
        key: &ObjectKey,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> AppResult<()> {
        let token = self.access_token().await?;

        let response = self
            .http
            .post(format!(
                "https://storage.googleapis.com/upload/storage/v1/b/{bucket}/o"
            ))
            // `query` percent-encodes the object name, which is the only part of this request that
            // is not a constant.
            .query(&[("uploadType", "media"), ("name", key.as_str())])
            .bearer_auth(token)
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .header(reqwest::header::CACHE_CONTROL, OBJECT_CACHE_CONTROL)
            .body(bytes)
            .send()
            .await
            .map_err(|err| AppError::Internal(format!("GCS upload failed: {err}")))?;

        require_success(response, "GCS upload").await?;

        Ok(())
    }
}

fn capture_upload_endpoint(bucket: &str) -> AppResult<Url> {
    let mut url = Url::parse("https://storage.googleapis.com/upload/storage/v1/b/")
        .map_err(|_| resumable_upload_unavailable())?;
    url.path_segments_mut()
        .map_err(|_| resumable_upload_unavailable())?
        .pop_if_empty()
        .push(bucket)
        .push("o");
    Ok(url)
}

fn capture_session_url(bucket: &str, key: &ObjectKey, session: &SecretString) -> AppResult<Url> {
    let expected = capture_upload_endpoint(bucket)?;
    let raw = session.expose_secret();
    if raw.len() > 4096 {
        return Err(resumable_upload_unavailable());
    }
    let url = Url::parse(raw).map_err(|_| resumable_upload_unavailable())?;
    if url.origin() != expected.origin()
        || url.path() != expected.path()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(resumable_upload_unavailable());
    }
    let mut name = None;
    let mut upload_type = None;
    let mut upload_id = None;
    let mut generation = None;
    for (field, value) in url.query_pairs() {
        match field.as_ref() {
            "name" if name.is_none() => name = Some(value),
            "uploadType" if upload_type.is_none() => upload_type = Some(value),
            "upload_id" if upload_id.is_none() => upload_id = Some(value),
            "ifGenerationMatch" if generation.is_none() && value == "0" => generation = Some(value),
            _ => return Err(resumable_upload_unavailable()),
        }
    }
    if name.as_deref() != Some(key.as_str())
        || upload_type.as_deref() != Some("resumable")
        || !upload_id.is_some_and(|id| {
            !id.is_empty()
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
    {
        return Err(resumable_upload_unavailable());
    }
    Ok(url)
}

async fn confirm_capture_fence(client: &Client, url: Url) -> AppResult<()> {
    // A completed session or a successful cancellation gives terminal evidence for this writer.
    let cancellation = client
        .delete(url.clone())
        .header(reqwest::header::CONTENT_LENGTH, "0")
        .send()
        .await
        .map_err(|_| resumable_upload_unavailable())?;
    if cancellation.status().as_u16() == 499 {
        return Ok(());
    }
    let status = client
        .put(url)
        .header(reqwest::header::CONTENT_LENGTH, "0")
        .header(reqwest::header::CONTENT_RANGE, "bytes */*")
        .send()
        .await
        .map_err(|_| resumable_upload_unavailable())?
        .status();
    // 410 is the documented no-longer-valid session response. A generic 404 does not prove that
    // this particular previously active capability is gone.
    match status {
        StatusCode::OK | StatusCode::CREATED | StatusCode::GONE => Ok(()),
        _ => Err(resumable_upload_unavailable()),
    }
}

#[async_trait]
impl FileStorage for GcsFileStorage {
    fn supports_private_resumable_upload(&self) -> bool {
        self.private_bucket.is_some()
    }

    async fn begin_private_resumable_upload(
        &self,
        key: &ObjectKey,
        mime: &str,
    ) -> AppResult<SecretString> {
        let bucket = self.bucket_for(BucketKind::Private)?;
        let token = self
            .access_token()
            .await
            .map_err(|_| resumable_upload_unavailable())?;
        let url = capture_upload_endpoint(bucket)?;
        let response = self
            .send_capture(
                self.capture_http
                    .post(url)
                    .query(&[
                        ("uploadType", "resumable"),
                        ("name", key.as_str()),
                        ("ifGenerationMatch", "0"),
                    ])
                    .bearer_auth(token)
                    .header("X-Upload-Content-Type", mime)
                    .json(&serde_json::json!({"cacheControl": "private, no-store"})),
            )
            .await?;
        if !matches!(response.status(), StatusCode::OK | StatusCode::CREATED) {
            return Err(resumable_upload_unavailable());
        }
        let session = SecretString::from(
            response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|location| location.to_str().ok())
                .ok_or_else(resumable_upload_unavailable)?
                .to_owned(),
        );
        capture_session_url(bucket, key, &session)?;
        Ok(session)
    }

    async fn put_private_resumable_upload(
        &self,
        key: &ObjectKey,
        session: &SecretString,
        bytes: Vec<u8>,
    ) -> AppResult<()> {
        let url = capture_session_url(self.bucket_for(BucketKind::Private)?, key, session)?;
        let status = self
            .send_capture(self.capture_http.put(url).body(bytes))
            .await?
            .status();
        match status {
            StatusCode::OK | StatusCode::CREATED => Ok(()),
            _ => Err(resumable_upload_unavailable()),
        }
    }

    async fn fence_private_resumable_upload(
        &self,
        key: &ObjectKey,
        session: &SecretString,
    ) -> AppResult<()> {
        let url = capture_session_url(self.bucket_for(BucketKind::Private)?, key, session)?;
        confirm_capture_fence(&self.capture_http, url).await
    }

    #[instrument(skip(self, image), fields(bucket = %self.bucket, key = %key))]
    async fn upload_image(&self, key: &ObjectKey, image: &ImageUpload) -> AppResult<ObjectUrl> {
        self.upload(
            &self.bucket,
            key,
            image.format().mime(),
            image.bytes().to_vec(),
        )
        .await?;

        Ok(object_url(&self.public_base_url, key))
    }

    #[instrument(skip(self, bytes), fields(bytes = bytes.len(), key = %key))]
    async fn store_object(
        &self,
        bucket: BucketKind,
        key: &ObjectKey,
        content_type: &str,
        bytes: Vec<u8>,
    ) -> AppResult<()> {
        self.upload(self.bucket_for(bucket)?, key, content_type, bytes)
            .await
    }

    async fn delete_object(&self, bucket: BucketKind, key: &ObjectKey) -> AppResult<()> {
        let token = self.access_token().await?;
        let url = format!(
            "https://storage.googleapis.com/storage/v1/b/{}",
            self.bucket_for(bucket)?
        );
        delete_gcs_object(&self.http, &url, &token, key).await
    }

    #[instrument(skip(self), fields(key = %key))]
    async fn read_object(&self, bucket: BucketKind, key: &ObjectKey) -> AppResult<StoredObject> {
        self.read_object_bounded(bucket, key, usize::MAX).await
    }

    async fn read_object_bounded(
        &self,
        bucket: BucketKind,
        key: &ObjectKey,
        max_bytes: usize,
    ) -> AppResult<StoredObject> {
        let token = self.access_token().await?;
        let bucket = self.bucket_for(bucket)?;

        let response = self
            .http
            .get(format!(
                "https://storage.googleapis.com/storage/v1/b/{bucket}/o/{key}",
                key = urlencoding(key.as_str()),
            ))
            .query(&[("alt", "media")])
            .bearer_auth(token)
            .send()
            .await
            .map_err(|err| AppError::Internal(format!("GCS read failed: {err}")))?;

        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(AppError::NotFound("Stored object is missing".into()));
        }
        if !response.status().is_success() {
            return Err(AppError::Internal("GCS read refused".into()));
        }

        // What the object was stored as, which is what the download route serves it as.
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or(DEFAULT_CONTENT_TYPE)
            .to_string();

        let bytes = read_bounded_body(response, max_bytes).await?;

        Ok(StoredObject {
            content_type,
            bytes,
        })
    }
}

// The JSON API uses 404 for both a missing object and a missing bucket. Confirm the
// configured bucket still exists before settling an already-missing object.
async fn delete_gcs_object(
    client: &Client,
    bucket_url: &str,
    token: &str,
    key: &ObjectKey,
) -> AppResult<()> {
    use reqwest::StatusCode;

    let failure =
        || AppError::ServiceUnavailable("Private object deletion could not be confirmed".into());
    let response = client
        .delete(format!("{bucket_url}/o/{}", urlencoding(key.as_str())))
        .bearer_auth(token)
        .send()
        .await
        .map_err(|_| failure())?;
    match response.status() {
        StatusCode::NO_CONTENT => Ok(()),
        StatusCode::NOT_FOUND => {
            let status = client
                .get(bucket_url)
                .query(&[("fields", "name")])
                .bearer_auth(token)
                .send()
                .await
                .map_err(|_| failure())?
                .status();
            if status == StatusCode::OK {
                Ok(())
            } else {
                Err(failure())
            }
        }
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Err(AppError::Forbidden(
            "Private object deletion was refused".into(),
        )),
        _ => Err(failure()),
    }
}

async fn read_bounded_body(response: reqwest::Response, max_bytes: usize) -> AppResult<Vec<u8>> {
    let declared = response
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if declared
        .into_iter()
        .chain(response.content_length())
        .any(|size| size > max_bytes as u64)
    {
        return Err(AppError::BadRequest(
            "Stored object exceeds read limit".into(),
        ));
    }
    use futures::StreamExt;
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| AppError::Internal("GCS read interrupted".into()))?;
        if chunk.len() > max_bytes.saturating_sub(bytes.len()) {
            return Err(AppError::BadRequest(
                "Stored object exceeds read limit".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }

    Ok(bytes)
}

/// What an object with no recorded type is served as: bytes to save, never something to run.
const DEFAULT_CONTENT_TYPE: &str = "application/octet-stream";

/// An object name as a *path segment* of the JSON API's read URL.
///
/// The slashes in a key are part of the name, not path structure, so they have to be encoded --
/// `attachments/a.png` is one object, not a folder and a file, and Google answers 404 for the
/// unencoded form.
fn urlencoding(key: &str) -> String {
    key.bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            other => format!("%{other:02X}"),
        })
        .collect()
}

/// The public URL an object is served from.
///
/// A free function rather than a method so it can be tested without a signing key: the base URL is
/// the one piece of upload configuration a deployment gets to change, and getting it wrong is what
/// puts a broken `<img src>` on every page.
fn object_url(public_base_url: &str, key: &ObjectKey) -> ObjectUrl {
    ObjectUrl::new(format!(
        "{base}/{key}",
        base = public_base_url.trim_end_matches('/'),
    ))
}

/// The service account key, out of the base64 the environment carries it in.
fn decode_service_account_key(encoded: &str) -> anyhow::Result<ServiceAccountKey> {
    // Trimmed because a key pasted into a secret store arrives with whatever whitespace the
    // terminal that produced it added.
    let decoded = BASE64.decode(encoded.trim().as_bytes()).map_err(|err| {
        anyhow::anyhow!("GCS_SERVICE_ACCOUNT_JSON_BASE64 is not valid base64: {err}")
    })?;

    serde_json::from_slice(&decoded).map_err(|err| {
        anyhow::anyhow!("GCS_SERVICE_ACCOUNT_JSON_BASE64 is not a service account key: {err}")
    })
}

/// Turn a non-2xx answer into an error carrying what Google said about it.
///
/// Google's failures are described in the *body*, not the status line, so a bare status code
/// ("403") would leave a misconfigured bucket indistinguishable from a key without permission.
async fn require_success(response: reqwest::Response, what: &str) -> AppResult<reqwest::Response> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }

    let detail = response.text().await.unwrap_or_default();
    let detail = detail.trim();

    Err(AppError::Internal(if detail.is_empty() {
        format!("{what} was refused with {status}")
    } else {
        format!("{what} was refused with {status}: {detail}")
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn meeting_in_person_capture_gcs_sends_conditional_metadata_then_exact_private_media() {
        use crate::adapters::meetings::tests::{Server, response};
        use serde_json::json;

        let upload_path = "/upload/storage/v1/b/fixture-private/o";
        let key =
            ObjectKey::new("meetings/fixture-company/fixture-session/capture/0/fixture-digest");
        let location = format!(
            "https://storage.googleapis.com{upload_path}?uploadType=resumable&name={}&upload_id=fixture-1",
            urlencoding(key.as_str())
        );
        let initiation = |location: &str| {
            axum::response::Response::builder()
                .status(200)
                .header("location", location)
                .body(axum::body::Body::empty())
                .unwrap()
        };
        let peer = Server::start([
            initiation(&location),
            response(201, json!({})),
            initiation(&location.replace("storage.googleapis.com", "wrong-origin.example")),
        ])
        .await;
        let storage = GcsFileStorage {
            bucket: "fixture-public".into(),
            private_bucket: Some("fixture-private".into()),
            public_base_url: "https://fixture-public.example".into(),
            client_email: "fixture@example.test".into(),
            token_uri: "https://unused.example/oauth".into(),
            signing_key: EncodingKey::from_secret(b"unused-test-signer"),
            header: Header::new(Algorithm::HS256),
            http: gcs_http_client(REQUEST_TIMEOUT).unwrap(),
            capture_http: gcs_http_client(Duration::from_secs(8)).unwrap(),
            capture_peer: Some(Url::parse(&peer.base).unwrap()),
            token: RwLock::new(Some(AccessToken {
                value: "fixture-token".into(),
                usable_until: Utc::now() + chrono::Duration::minutes(5),
            })),
        };
        let capability = storage
            .begin_private_resumable_upload(&key, "audio/wav")
            .await
            .unwrap();
        let media = b"RIFF-fixture-audio".to_vec();
        assert!(
            storage
                .put_private_resumable_upload(
                    &ObjectKey::new("meetings/another-object"),
                    &capability,
                    media.clone()
                )
                .await
                .is_err()
        );
        assert_eq!(peer.calls().len(), 1);
        storage
            .put_private_resumable_upload(&key, &capability, media.clone())
            .await
            .unwrap();
        assert!(
            storage
                .begin_private_resumable_upload(&key, "audio/wav")
                .await
                .is_err()
        );
        let calls = peer.calls();
        assert_eq!(calls.len(), 3);
        assert_eq!(
            (&calls[0].0[..], &calls[1].0[..], &calls[2].0[..]),
            ("POST", "PUT", "POST")
        );
        let initiated =
            Url::parse(&format!("https://storage.googleapis.com{}", calls[0].1)).unwrap();
        let query: std::collections::BTreeMap<_, _> =
            initiated.query_pairs().into_owned().collect();
        assert_eq!(initiated.path(), upload_path);
        assert_eq!(query.get("name").map(String::as_str), Some(key.as_str()));
        assert_eq!(
            query.get("uploadType").map(String::as_str),
            Some("resumable")
        );
        assert_eq!(
            query.get("ifGenerationMatch").map(String::as_str),
            Some("0")
        );
        assert_eq!(query.len(), 3);
        assert_eq!(peer.headers(0)["authorization"], "Bearer fixture-token");
        assert_eq!(peer.headers(0)["x-upload-content-type"], "audio/wav");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&peer.body(0)).unwrap(),
            json!({"cacheControl":"private, no-store"})
        );
        assert_eq!(
            calls[1].1,
            Url::parse(&location).unwrap()[url::Position::BeforePath..]
        );
        assert_eq!(peer.body(1).as_ref(), media.as_slice());
        assert!(peer.headers(1).get("authorization").is_none());
    }

    #[test]
    fn meeting_in_person_capture_gcs_validates_exact_resumable_location() {
        let key = ObjectKey::new("meetings/company/session/capture/0/sha256");
        let base = "https://storage.googleapis.com/upload/storage/v1/b/private/o";
        let suffix = "uploadType=resumable&name=meetings%2Fcompany%2Fsession%2Fcapture%2F0%2Fsha256&upload_id=fixture-1";
        let good = format!("{base}?{suffix}");
        assert!(capture_session_url("private", &key, &SecretString::from(good.clone())).is_ok());
        for invalid in [
            good.replace("storage.googleapis.com", "other.example"),
            good.replace("/b/private/o", "/b/public/o"),
            good.replace("session%2F", "other-session%2F"),
            good.replace("uploadType=resumable", "uploadType=media"),
            format!("{good}&name=duplicate"),
            format!("{good}&ifGenerationMatch=1"),
        ] {
            assert!(capture_session_url("private", &key, &SecretString::from(invalid)).is_err());
        }
    }

    #[tokio::test]
    async fn meeting_in_person_capture_gcs_terminal_response_fences_the_exact_upload() {
        use crate::adapters::meetings::tests::{Server, response};
        use serde_json::json;
        let peer = Server::start([
            response(499, json!({})),
            response(404, json!({})),
            response(200, json!({})),
            response(404, json!({})),
            response(404, json!({})),
        ])
        .await;
        let url = Url::parse(&format!("{}/resumable-test-fixture", peer.base)).unwrap();
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        for expected in [true, true, false] {
            assert_eq!(
                confirm_capture_fence(&client, url.clone()).await.is_ok(),
                expected
            );
        }
        assert_eq!(
            peer.calls()
                .iter()
                .map(|(method, path)| (method.as_str(), path.as_str()))
                .collect::<Vec<_>>(),
            ["DELETE", "DELETE", "PUT", "DELETE", "PUT"]
                .map(|method| (method, "/resumable-test-fixture"))
        );
        assert_eq!(peer.headers(2)["content-range"], "bytes */*");
    }

    #[tokio::test]
    async fn jev_assets_storage_read_bound_declared_and_streamed() {
        fn response(chunks: Vec<&'static [u8]>, length: Option<usize>) -> reqwest::Response {
            let stream = futures::stream::iter(chunks.into_iter().map(Ok::<_, std::io::Error>));
            let mut builder = axum::http::Response::builder();
            if let Some(length) = length {
                builder = builder.header("content-length", length);
            }
            builder
                .body(reqwest::Body::wrap_stream(stream))
                .unwrap()
                .into()
        }
        assert_eq!(
            read_bounded_body(response(vec![b"ab", b"cd"], None), 4)
                .await
                .unwrap(),
            b"abcd"
        );
        assert!(
            read_bounded_body(response(vec![b"ab", b"cde"], None), 4)
                .await
                .is_err()
        );
        assert!(
            read_bounded_body(response(vec![], Some(5)), 4)
                .await
                .is_err()
        );
    }

    #[test]
    fn a_base64_key_is_decoded_into_its_fields() {
        let json = r#"{
            "type": "service_account",
            "client_email": "uploader@example.iam.gserviceaccount.com",
            "private_key_id": "abc123",
            "private_key": "-----BEGIN PRIVATE KEY-----\nnot-a-real-key\n-----END PRIVATE KEY-----\n"
        }"#;

        let key = decode_service_account_key(&BASE64.encode(json)).expect("a well-formed key");

        assert_eq!(key.client_email, "uploader@example.iam.gserviceaccount.com");
        assert_eq!(key.private_key_id.as_deref(), Some("abc123"));
        // Absent from the file, so it falls back to Google's public token endpoint.
        assert_eq!(key.token_uri, "https://oauth2.googleapis.com/token");
        // The escaped newlines have to survive as real ones, or the PEM will not parse.
        assert!(key.private_key.contains("-----BEGIN PRIVATE KEY-----\n"));
    }

    #[test]
    fn whitespace_around_the_encoded_key_is_tolerated() {
        let json = r#"{"client_email":"a@b.com","private_key":"x"}"#;
        let padded = format!("\n  {}  \n", BASE64.encode(json));

        assert!(decode_service_account_key(&padded).is_ok());
    }

    #[test]
    fn an_object_url_joins_the_base_and_the_key_exactly_once() {
        let key = ObjectKey::new("avatars/abc.png");

        assert_eq!(
            object_url("https://storage.googleapis.com/pics", &key),
            ObjectUrl::new("https://storage.googleapis.com/pics/avatars/abc.png")
        );
        // A base URL copied out of a console keeps its trailing slash; the URL must not double up.
        assert_eq!(
            object_url("https://cdn.example.com/", &key),
            ObjectUrl::new("https://cdn.example.com/avatars/abc.png")
        );
    }

    #[test]
    fn an_object_name_is_encoded_whole_for_the_read_url() {
        // The slash is part of the name, so it must not read as path structure.
        assert_eq!(
            urlencoding("attachments/9f2c.png"),
            "attachments%2F9f2c.png"
        );
        assert_eq!(urlencoding("a b"), "a%20b");
        assert_eq!(urlencoding("plain-name_1.0~"), "plain-name_1.0~");
    }

    #[test]
    fn a_key_that_is_not_base64_or_not_a_key_is_refused() {
        assert!(decode_service_account_key("not base64 at all!!").is_err());
        assert!(decode_service_account_key(&BASE64.encode("{}")).is_err());
    }
}

#[cfg(test)]
mod meeting_deletion_tests {
    use super::*;
    use axum::{
        Router,
        http::StatusCode,
        response::IntoResponse,
        routing::{delete, get},
    };

    #[tokio::test]
    async fn meeting_domain_and_schema_gcs_private_delete_distinguishes_confirmed_absence_and_failure()
     {
        use std::{
            sync::{
                Arc,
                atomic::{AtomicUsize, Ordering},
            },
            time::Duration,
        };

        let calls = Arc::new(AtomicUsize::new(0));
        let delete_calls = calls.clone();
        let redirect_calls = Arc::new(AtomicUsize::new(0));
        let unexpected = redirect_calls.clone();
        let routes = Router::new()
            .route(
                "/bucket/o/{key}",
                delete(
                    move |axum::extract::Path(key): axum::extract::Path<String>| {
                        let calls = delete_calls.clone();
                        async move {
                            assert_eq!(key, "company/session/private.json");
                            match calls.fetch_add(1, Ordering::SeqCst) {
                                0 => StatusCode::NO_CONTENT.into_response(),
                                1 => StatusCode::NOT_FOUND.into_response(),
                                2 => StatusCode::FORBIDDEN.into_response(),
                                3 => (
                                    StatusCode::TEMPORARY_REDIRECT,
                                    [("location", "/unexpected")],
                                )
                                    .into_response(),
                                _ => {
                                    tokio::time::sleep(Duration::from_secs(2)).await;
                                    StatusCode::NO_CONTENT.into_response()
                                }
                            }
                        }
                    },
                ),
            )
            .route("/bucket", get(|| async { StatusCode::OK }))
            .route(
                "/unexpected",
                delete(move || async move {
                    unexpected.fetch_add(1, Ordering::SeqCst);
                    StatusCode::NO_CONTENT
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/bucket", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let client = gcs_http_client(Duration::from_millis(300)).unwrap();
        let key = ObjectKey::new("company/session/private.json");
        delete_gcs_object(&client, &url, "fixture", &key)
            .await
            .unwrap();
        delete_gcs_object(&client, &url, "fixture", &key)
            .await
            .unwrap();
        assert!(matches!(
            delete_gcs_object(&client, &url, "fixture", &key).await,
            Err(AppError::Forbidden(_))
        ));
        assert!(matches!(
            delete_gcs_object(&client, &url, "fixture", &key).await,
            Err(AppError::ServiceUnavailable(_))
        ));
        assert_eq!(redirect_calls.load(Ordering::SeqCst), 0);
        assert!(matches!(
            delete_gcs_object(&client, &url, "fixture", &key).await,
            Err(AppError::ServiceUnavailable(_))
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 5);
        server.abort();
    }
}
