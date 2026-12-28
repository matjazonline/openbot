//! Shared bounded HTTP transport for owned connections and private integration execution.
use crate::{
    app_error::{AppError, AppResult},
    application::workflow::http::*,
    entities::mcp::McpEndpoint,
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Operator-owned exact origins. The shared MCP destination policy supplies vetted,
/// pinned DNS, no proxies/redirects/retries and TLS hostname verification.
#[derive(Clone, Default)]
pub struct HttpDestinationPolicy(crate::adapters::mcp::policy::EndpointPolicy);
impl HttpDestinationPolicy {
    pub fn new(private_origins: impl IntoIterator<Item = String>) -> AppResult<Self> {
        let origins = private_origins
            .into_iter()
            .map(|s| HttpOrigin::parse(&s).map(|origin| format!("{}/", origin.as_str())))
            .collect::<AppResult<Vec<_>>>()?;
        Ok(Self(crate::adapters::mcp::policy::EndpointPolicy::new(
            origins,
        )?))
    }

    /// Refuses every request to `service_url`'s origin (the memory service, phase 05 E5).
    pub fn reserving(self, service_url: &str) -> AppResult<Self> {
        self.0.reserving(service_url).map(Self)
    }
}

/// A guarded client together with the one origin whose addresses it resolved and checked.
///
/// The inner client is private: every request is built through [`Self::request`], which refuses
/// any URL on another origin. A request can therefore never leave for a host the destination
/// policy did not vet, even when a caller re-reads its connection after the DNS check and the
/// origin has changed (finding 03 #2). `reqwest::RequestBuilder::build_split` would hand the
/// inner client back; nothing calls it, and nothing may.
#[derive(Clone)]
pub(crate) struct PinnedClient {
    client: reqwest::Client,
    origin: url::Origin,
}

impl PinnedClient {
    /// A loopback test client that no destination policy built, pinned all the same.
    #[cfg(test)]
    pub(crate) fn for_test(client: reqwest::Client, origin: &HttpOrigin) -> Self {
        Self::new(client, origin).expect("a tuple origin")
    }

    fn new(client: reqwest::Client, origin: &HttpOrigin) -> Option<Self> {
        let origin = url::Url::parse(origin.as_str()).ok()?.origin();
        origin.is_tuple().then_some(Self { client, origin })
    }

    /// A request to `url`, which must be on the pinned origin (scheme, host and effective port).
    pub(crate) fn request(
        &self,
        method: reqwest::Method,
        url: url::Url,
    ) -> AppResult<reqwest::RequestBuilder> {
        if url.origin() != self.origin {
            return Err(AppError::Forbidden(
                "HTTP destination changed after resolution".into(),
            ));
        }
        Ok(self.client.request(method, url))
    }

    pub(crate) fn get(&self, url: &str) -> AppResult<reqwest::RequestBuilder> {
        self.request(reqwest::Method::GET, parse_url(url)?)
    }

    pub(crate) fn post(&self, url: &str) -> AppResult<reqwest::RequestBuilder> {
        self.request(reqwest::Method::POST, parse_url(url)?)
    }
}

fn parse_url(url: &str) -> AppResult<url::Url> {
    url::Url::parse(url).map_err(|_| AppError::BadRequest("Invalid HTTP destination URL".into()))
}

pub(crate) async fn client(
    policy: &HttpDestinationPolicy,
    origin: &HttpOrigin,
) -> AppResult<PinnedClient> {
    resolve_client(policy, origin).await.map_err(|_| failed())
}

/// For deployment-owned targets only. Unlike a tenant connection, a fixed operator origin
/// may resolve to private addresses. Plain HTTP still needs an all-loopback address set.
pub(crate) async fn operator_client(origin: &HttpOrigin) -> AppResult<PinnedClient> {
    let url = parse_url(origin.as_str())?;
    let host = url.host_str().ok_or_else(failed)?.trim_matches(['[', ']']);
    let port = url.port_or_known_default().ok_or_else(failed)?;
    let addresses: Vec<_> = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::net::lookup_host((host, port)),
    )
    .await
    .map_err(|_| failed())?
    .map_err(|_| failed())?
    .take(17)
    .collect();
    if addresses.is_empty()
        || addresses.len() > 16
        || (url.scheme() != "https" && !addresses.iter().all(|address| address.ip().is_loopback()))
    {
        return Err(failed());
    }
    let client = crate::adapters::mcp::policy::pinned_client_builder(host, &addresses)
        .build()
        .map_err(|_| failed())?;
    PinnedClient::new(client, origin).ok_or_else(failed)
}

/// Why no client could be built for an origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClientRefusal {
    /// The policy refuses the destination (private, reserved, sandbox wall, reserved service).
    Refused,
    /// The host did not resolve, or the resolver timed out. Nothing was decided about it; a
    /// later attempt may succeed.
    Unresolved,
}

/// [`client`], telling a policy refusal from a resolver failure, for callers that retry the
/// second (chat delivery, finding 01 #7).
pub(crate) async fn resolve_client(
    policy: &HttpDestinationPolicy,
    origin: &HttpOrigin,
) -> Result<PinnedClient, ClientRefusal> {
    if crate::application::integrations::manifests::reserved_google_mcp(origin.as_str()) {
        return Err(ClientRefusal::Refused);
    }
    let endpoint = McpEndpoint::try_from(format!("{}/", origin.as_str()))
        .map_err(|_| ClientRefusal::Refused)?;
    let client = policy
        .0
        .client(&endpoint)
        .await
        .map_err(|error| match error {
            AppError::ServiceUnavailable(_) => ClientRefusal::Unresolved,
            _ => ClientRefusal::Refused,
        })?;
    PinnedClient::new(client, origin).ok_or(ClientRefusal::Refused)
}
pub(crate) fn request_url(origin: &HttpOrigin, request: &HttpRequest) -> AppResult<url::Url> {
    let mut url = url::Url::parse(origin.as_str()).map_err(|_| failed())?;
    let (path, query) = request
        .path
        .as_str()
        .split_once('?')
        .map_or((request.path.as_str(), None), |(path, query)| {
            (path, Some(query))
        });
    url.set_path(path);
    url.set_query(query);
    if url.origin().ascii_serialization() != origin.as_str() {
        return Err(failed());
    }
    Ok(url)
}

pub(crate) enum HttpAuthentication<'a> {
    None,
    Bearer(&'a SecretString),
    Header(&'a str, &'a SecretString),
    Basic(&'a SecretString),
}
impl HttpAuthentication<'_> {
    fn secret(&self) -> Option<&SecretString> {
        match self {
            Self::None => None,
            Self::Bearer(value) | Self::Header(_, value) | Self::Basic(value) => Some(value),
        }
    }
}

pub(crate) async fn send(
    client: &PinnedClient,
    connection: &HttpConnection,
    secret: Option<&SecretString>,
    request: HttpRequest,
) -> AppResult<Value> {
    let authentication = secret.map_or(HttpAuthentication::None, HttpAuthentication::Bearer);
    send_authenticated(client, &connection.origin, authentication, request).await
}

pub(crate) async fn send_authenticated(
    client: &PinnedClient,
    origin: &HttpOrigin,
    authentication: HttpAuthentication<'_>,
    request: HttpRequest,
) -> AppResult<Value> {
    let url = request_url(origin, &request)?;
    let method =
        reqwest::Method::from_bytes(request.method.as_str().as_bytes()).map_err(|_| failed())?;
    let mut outgoing = client.request(method, url)?;
    for (name, value) in request.headers {
        outgoing = outgoing.header(name, value);
    }
    outgoing = match &authentication {
        HttpAuthentication::None => outgoing,
        HttpAuthentication::Bearer(secret) => outgoing.bearer_auth(secret.expose_secret()),
        HttpAuthentication::Header(name, secret) => outgoing.header(*name, secret.expose_secret()),
        HttpAuthentication::Basic(secret) => outgoing.header(
            reqwest::header::AUTHORIZATION,
            format!("Basic {}", secret.expose_secret()),
        ),
    };
    if let Some(body) = request.body {
        outgoing = outgoing.json(&body);
    }
    let response = outgoing.send().await.map_err(|_| failed())?;
    bounded_response(response, authentication.secret()).await
}

async fn bounded_response(
    mut response: reqwest::Response,
    secret: Option<&SecretString>,
) -> AppResult<Value> {
    let status = response.status().as_u16();
    // Neither redirects nor remote failure responses establish a safe replay contract.
    if !(200..300).contains(&status)
        || response
            .content_length()
            .is_some_and(|n| n > MAX_HTTP_RESPONSE as u64)
    {
        return Err(failed());
    }
    let mut headers = BTreeMap::new();
    if let Some(value) = response.headers().get("content-type") {
        let value = value.to_str().map_err(|_| failed())?;
        if value.len() > 256 {
            return Err(failed());
        }
        headers.insert(
            "content-type",
            crate::adapters::redaction::redact_text(value, secret),
        );
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| failed())? {
        if bytes.len().saturating_add(chunk.len()) > MAX_HTTP_RESPONSE {
            return Err(failed());
        }
        bytes.extend_from_slice(&chunk);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| failed())?;
    let mut body = serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned()));
    if !crate::adapters::redaction::redact_json(&mut body, secret) {
        return Err(failed());
    }
    let result = json!({"status":status,"headers":headers,"body":body});
    if serde_json::to_vec(&result).map_err(|_| failed())?.len() > 65_536 {
        return Err(failed());
    }
    Ok(result)
}

fn failed() -> AppError {
    AppError::BadRequest("HTTP action did not produce an accepted result".into())
}

/// Bounded, status- and `Retry-After`-preserving guarded HTTP response (`ET-P03-D3`). The caller
/// chooses the body bound, at most `MAX_INBOUND_EVENT_PAYLOAD_BYTES` (1 MiB).
pub(crate) struct GuardedWatcherHttpResponse {
    pub status: u16,
    pub headers: BTreeMap<&'static str, String>,
    pub body: Value,
    pub body_bytes: usize,
    pub retry_after_secs: Option<u64>,
}

/// The upstream's retry hint in seconds, clamped to `[1, 3600]`: `Retry-After` when present,
/// otherwise the wait until `x-ratelimit-reset` when `x-ratelimit-remaining` is `0` (GitHub's
/// primary rate limit answers 403 with only those, finding 03 #12).
fn retry_after_secs(headers: &reqwest::header::HeaderMap, now_unix: i64) -> Option<u64> {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
    };
    let secs = header("retry-after")
        .and_then(|value| value.parse::<u64>().ok())
        .or_else(|| {
            if header("x-ratelimit-remaining")? != "0" {
                return None;
            }
            let reset = header("x-ratelimit-reset")?.parse::<i64>().ok()?;
            // A reset already past still asks for the one-second minimum.
            u64::try_from(reset.saturating_sub(now_unix).max(0)).ok()
        })?;
    Some(secs.clamp(1, 3_600))
}

/// Why a bounded send produced no response.
#[derive(Debug)]
pub(crate) enum GuardedSendError {
    /// The response body is over the caller's bound: a property of the source, not a transient
    /// failure (finding 03 #6).
    TooLarge,
    /// Anything else: a refused destination, a transport failure or an unreadable body.
    Failed(AppError),
}

impl From<AppError> for GuardedSendError {
    fn from(error: AppError) -> Self {
        Self::Failed(error)
    }
}

/// Send one authenticated guarded HTTP request returning HTTP status, clamped `Retry-After`,
/// and redacted parsed JSON body (bounded by `max_response_bytes`, hard-capped at 1 MiB).
pub(crate) async fn send_bounded(
    client: &PinnedClient,
    origin: &HttpOrigin,
    authentication: HttpAuthentication<'_>,
    request: HttpRequest,
    max_response_bytes: usize,
) -> Result<GuardedWatcherHttpResponse, GuardedSendError> {
    let cap = max_response_bytes.clamp(
        1,
        crate::application::transport::MAX_INBOUND_EVENT_PAYLOAD_BYTES,
    );
    let url = request_url(origin, &request)?;
    let method =
        reqwest::Method::from_bytes(request.method.as_str().as_bytes()).map_err(|_| failed())?;
    let mut outgoing = client.request(method, url)?;
    for (name, value) in request.headers {
        outgoing = outgoing.header(name, value);
    }
    outgoing = match &authentication {
        HttpAuthentication::None => outgoing,
        HttpAuthentication::Bearer(secret) => outgoing.bearer_auth(secret.expose_secret()),
        HttpAuthentication::Header(name, secret) => outgoing.header(*name, secret.expose_secret()),
        HttpAuthentication::Basic(secret) => outgoing.header(
            reqwest::header::AUTHORIZATION,
            format!("Basic {}", secret.expose_secret()),
        ),
    };
    if let Some(body) = request.body {
        outgoing = outgoing.json(&body);
    }
    let mut response = outgoing.send().await.map_err(|error| {
        AppError::Internal(format!("Guarded watcher HTTP request failed: {error}"))
    })?;
    let status = response.status().as_u16();
    let retry_after_secs = retry_after_secs(response.headers(), chrono::Utc::now().timestamp());

    let mut headers = BTreeMap::new();
    if let Some(value) = response.headers().get("content-type")
        && let Ok(text) = value.to_str()
        && text.len() <= 256
    {
        headers.insert(
            "content-type",
            crate::adapters::redaction::redact_text(text, authentication.secret()),
        );
    }

    if !(200..300).contains(&status) {
        return Ok(GuardedWatcherHttpResponse {
            status,
            headers,
            body: Value::Null,
            body_bytes: 0,
            retry_after_secs,
        });
    }

    if response.content_length().is_some_and(|n| n > cap as u64) {
        return Err(GuardedSendError::TooLarge);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| AppError::Internal(format!("Watcher HTTP body read failed: {error}")))?
    {
        if bytes.len().saturating_add(chunk.len()) > cap {
            return Err(GuardedSendError::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| AppError::BadRequest("Watcher HTTP response is not valid UTF-8".into()))?;
    let mut body = serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_owned()));
    if !crate::adapters::redaction::redact_json(&mut body, authentication.secret()) {
        return Err(failed().into());
    }
    Ok(GuardedWatcherHttpResponse {
        status,
        headers,
        body,
        body_bytes: bytes.len(),
        retry_after_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn pinned(origin: &str) -> PinnedClient {
        PinnedClient::for_test(reqwest::Client::new(), &HttpOrigin::parse(origin).unwrap())
    }

    fn url(raw: &str) -> url::Url {
        url::Url::parse(raw).unwrap()
    }

    /// Finding 03 #2 (D7 r2): only the resolved origin can be requested.
    #[test]
    fn a_pinned_client_requests_only_its_own_origin() {
        let client = pinned("https://api.example.com");
        let get = reqwest::Method::GET;
        assert!(
            client
                .request(get.clone(), url("https://api.example.com/v1/items?page=2"))
                .is_ok()
        );
        // The default port written out is the same origin.
        assert!(
            client
                .request(get.clone(), url("https://api.example.com:443/v1"))
                .is_ok()
        );
        for other in [
            "https://evil.example.com/v1",
            "http://api.example.com/v1",
            "https://api.example.com:8443/v1",
            "https://169.254.169.254/latest",
        ] {
            assert!(
                matches!(
                    client.request(get.clone(), url(other)),
                    Err(AppError::Forbidden(_))
                ),
                "{other} must be refused"
            );
        }
        assert!(client.get("https://evil.example.com/").is_err());
        assert!(client.post("https://api.example.com/hook").is_ok());
    }

    /// A listener that counts connections and answers each with `body`.
    async fn listener(body: Vec<u8>) -> (String, Arc<AtomicUsize>) {
        let socket = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://127.0.0.1:{}", socket.local_addr().unwrap().port());
        let connections = Arc::new(AtomicUsize::new(0));
        let counted = connections.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = socket.accept().await {
                counted.fetch_add(1, Ordering::SeqCst);
                let body = body.clone();
                tokio::spawn(async move {
                    let mut request = vec![0u8; 4096];
                    let _ = stream.read(&mut request).await;
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(head.as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                });
            }
        });
        (origin, connections)
    }

    fn get_items() -> HttpRequest {
        HttpRequest::parse(&json!({"method": "GET", "path": "/items"})).unwrap()
    }

    /// A send for another origin than the pinned one never reaches it (D7 r2), and a body over the
    /// caller's bound is the typed `TooLarge` (D9).
    #[tokio::test]
    async fn bounded_sends_stay_on_the_pinned_origin_and_type_an_oversized_body() {
        let (resolved, _) = listener(b"{}".to_vec()).await;
        let (other, other_connections) = listener(b"{}".to_vec()).await;
        let client = pinned(&resolved);
        let refused = send_bounded(
            &client,
            &HttpOrigin::parse(&other).unwrap(),
            HttpAuthentication::None,
            get_items(),
            1024,
        )
        .await;
        assert!(matches!(
            refused,
            Err(GuardedSendError::Failed(AppError::Forbidden(_)))
        ));
        assert_eq!(other_connections.load(Ordering::SeqCst), 0);

        let large = format!("\"{}\"", "x".repeat(150 * 1024)).into_bytes();
        let (origin, _) = listener(large).await;
        let client = pinned(&origin);
        let origin = HttpOrigin::parse(&origin).unwrap();
        let whole = send_bounded(
            &client,
            &origin,
            HttpAuthentication::None,
            get_items(),
            1024 * 1024,
        )
        .await
        .unwrap();
        assert_eq!(whole.body.as_str().map(str::len), Some(150 * 1024));
        assert!(matches!(
            send_bounded(
                &client,
                &origin,
                HttpAuthentication::None,
                get_items(),
                32 * 1024
            )
            .await,
            Err(GuardedSendError::TooLarge)
        ));
    }

    /// Finding 03 #12: GitHub's primary rate limit sends only `x-ratelimit-*`.
    #[test]
    fn the_retry_hint_falls_back_to_the_rate_limit_reset() {
        let headers = |pairs: &[(&'static str, &str)]| {
            let mut map = reqwest::header::HeaderMap::new();
            for (name, value) in pairs {
                map.insert(*name, value.parse().unwrap());
            }
            map
        };
        let now = 1_800_000_000;
        assert_eq!(
            retry_after_secs(&headers(&[("retry-after", "90")]), now),
            Some(90)
        );
        assert_eq!(
            retry_after_secs(
                &headers(&[
                    ("x-ratelimit-remaining", "0"),
                    ("x-ratelimit-reset", "1800000300")
                ]),
                now
            ),
            Some(300)
        );
        // An hour at most, a second at least.
        assert_eq!(
            retry_after_secs(
                &headers(&[
                    ("x-ratelimit-remaining", "0"),
                    ("x-ratelimit-reset", "1800090000")
                ]),
                now
            ),
            Some(3_600)
        );
        assert_eq!(
            retry_after_secs(
                &headers(&[
                    ("x-ratelimit-remaining", "0"),
                    ("x-ratelimit-reset", "1700000000")
                ]),
                now
            ),
            Some(1)
        );
        // Requests left means no limit was hit.
        assert_eq!(
            retry_after_secs(
                &headers(&[
                    ("x-ratelimit-remaining", "12"),
                    ("x-ratelimit-reset", "1800000300")
                ]),
                now
            ),
            None
        );
        assert_eq!(retry_after_secs(&headers(&[]), now), None);
    }
}
