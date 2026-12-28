use std::time::Duration;

use reqwest::{Method, RequestBuilder, Response, StatusCode};
use serde::de::DeserializeOwned;
use url::Url;

use crate::{
    adapters::guarded_http::{self, ClientRefusal, HttpDestinationPolicy},
    application::{
        meetings::ports::{ProviderError, ProviderResult},
        workflow::http::HttpOrigin,
    },
};

#[derive(Clone)]
pub(super) struct MeetingHttpEndpoint {
    base: Url,
    origin: HttpOrigin,
    boundary: Boundary,
}

#[derive(Clone, Copy)]
enum Boundary {
    Public,
    Operator,
}

impl MeetingHttpEndpoint {
    pub fn public(base: &str) -> ProviderResult<Self> {
        Self::new(base, Boundary::Public)
    }

    pub fn operator(base: &str) -> ProviderResult<Self> {
        Self::new(base, Boundary::Operator)
    }

    fn new(base: &str, boundary: Boundary) -> ProviderResult<Self> {
        let base = Url::parse(base).map_err(|_| ProviderError::Refused)?;
        if base.query().is_some()
            || base.fragment().is_some()
            || !base.username().is_empty()
            || base.password().is_some()
        {
            return Err(ProviderError::Refused);
        }
        let origin = HttpOrigin::parse(&base.origin().ascii_serialization())
            .map_err(|_| ProviderError::Refused)?;
        Ok(Self {
            base,
            origin,
            boundary,
        })
    }

    pub fn url(&self, path: &str) -> Url {
        let mut url = self.base.clone();
        let base_path = url.path().trim_end_matches('/');
        url.set_path(&format!("{base_path}/{path}"));
        url
    }

    pub async fn path(&self, method: Method, path: &str) -> ProviderResult<RequestBuilder> {
        self.request(method, self.url(path)).await
    }

    pub async fn request(&self, method: Method, url: Url) -> ProviderResult<RequestBuilder> {
        let client = match self.boundary {
            Boundary::Public => {
                guarded_http::resolve_client(&HttpDestinationPolicy::default(), &self.origin)
                    .await
                    .map_err(|error| match error {
                        ClientRefusal::Refused => ProviderError::Refused,
                        ClientRefusal::Unresolved => retryable(),
                    })?
            }
            Boundary::Operator => guarded_http::operator_client(&self.origin)
                .await
                .map_err(|_| retryable())?,
        };
        client
            .request(method, url)
            .map_err(|_| ProviderError::Refused)
    }
}

pub(super) async fn send(request: RequestBuilder) -> ProviderResult<Response> {
    request
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .map_err(|error| {
            if error.is_builder() {
                ProviderError::Refused
            } else {
                retryable()
            }
        })
}

/// Once the transport accepts a create, only the provider protocol can establish
/// that the side effect did not happen.
pub(super) async fn send_create(request: RequestBuilder) -> ProviderResult<Response> {
    let request = request.timeout(Duration::from_secs(25));
    request
        .try_clone()
        .ok_or(ProviderError::CreateNotSent)?
        .build()
        .map_err(|_| ProviderError::CreateNotSent)?;
    request
        .send()
        .await
        .map_err(|_| ProviderError::OutcomeUnknown)
}

pub(super) fn check_success(response: &Response) -> ProviderResult<()> {
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    let after_seconds = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .map(|seconds| seconds.min(120));
    Err(match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => ProviderError::Authentication,
        StatusCode::NOT_FOUND => ProviderError::NotFound,
        StatusCode::PAYLOAD_TOO_LARGE => ProviderError::TooLarge,
        StatusCode::TOO_MANY_REQUESTS | StatusCode::REQUEST_TIMEOUT => {
            ProviderError::Retryable { after_seconds }
        }
        status if status.is_server_error() => ProviderError::Retryable { after_seconds },
        _ => ProviderError::Refused,
    })
}

pub(super) fn retryable() -> ProviderError {
    ProviderError::Retryable {
        after_seconds: None,
    }
}

pub(super) async fn bounded_json<T: DeserializeOwned>(
    response: Response,
    cap: usize,
) -> ProviderResult<T> {
    check_success(&response)?;
    inspected_json(response, cap).await
}

pub(super) async fn inspected_json<T: DeserializeOwned>(
    mut response: Response,
    cap: usize,
) -> ProviderResult<T> {
    if response
        .content_length()
        .is_some_and(|len| len > cap as u64)
    {
        return Err(ProviderError::TooLarge);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| retryable())? {
        if chunk.len() > cap.saturating_sub(body.len()) {
            return Err(ProviderError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| ProviderError::InvalidResponse)
}
