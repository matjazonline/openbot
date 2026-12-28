//! The isolated worker's versioned contract and capability requirements are in contract.md.
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::{Method, RequestBuilder, StatusCode};
use secrecy::ExposeSecret;
use serde::Deserialize;
use serde_json::json;

use crate::{
    application::meetings::ports::{
        DiarizedTranscript, DispatchBotRequest, MAX_TRANSCRIPT_BYTES, MeetingBotProvider,
        ProviderAccount, ProviderError, ProviderEventKind, ProviderObservation, ProviderResult,
        ProviderSessionHandle,
    },
    entities::meeting::MeetingRequestId,
};

use super::http::{self, MeetingHttpEndpoint};

const MAX_STATUS: usize = 64 * 1024;

pub struct SelfHostedCaptureDriver {
    endpoint: MeetingHttpEndpoint,
}

impl SelfHostedCaptureDriver {
    pub fn new(base: &url::Url) -> ProviderResult<Self> {
        if base.scheme() != "https" {
            return Err(ProviderError::Refused);
        }
        Self::for_origin(base)
    }

    fn for_origin(base: &url::Url) -> ProviderResult<Self> {
        Ok(Self {
            endpoint: MeetingHttpEndpoint::operator(base.as_str())?,
        })
    }

    async fn request(
        &self,
        account: &ProviderAccount,
        method: Method,
        path: &str,
    ) -> ProviderResult<RequestBuilder> {
        Ok(self
            .endpoint
            .path(method, path)
            .await?
            .bearer_auth(account.api_key.expose_secret())
            .header("OpenBot-Provider-Account", account.id.as_uuid().to_string()))
    }

    async fn cleanup(
        &self,
        account: &ProviderAccount,
        method: Method,
        path: &str,
    ) -> ProviderResult<()> {
        let response = http::send(self.request(account, method, path).await?).await?;
        match response.status() {
            StatusCode::NO_CONTENT | StatusCode::NOT_FOUND => Ok(()),
            StatusCode::ACCEPTED => Err(http::retryable()),
            other if other.is_success() => Err(ProviderError::InvalidResponse),
            _ => http::check_success(&response),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct WorkerStatus {
    pub version: u8,
    pub handle: ProviderSessionHandle,
    pub request_id: MeetingRequestId,
    pub kind: ProviderEventKind,
    pub event_at: DateTime<Utc>,
    pub capture_ended: bool,
}

impl WorkerStatus {
    pub fn observation(self) -> ProviderResult<ProviderObservation> {
        if self.version != 1 || (self.kind == ProviderEventKind::Ready && !self.capture_ended) {
            return Err(ProviderError::InvalidResponse);
        }
        Ok(ProviderObservation {
            handle: self.handle,
            request: Some(self.request_id),
            kind: self.kind,
            event_at: self.event_at,
            capture_ended: self.capture_ended,
        })
    }
}

#[async_trait]
impl MeetingBotProvider for SelfHostedCaptureDriver {
    async fn dispatch_bot(
        &self,
        account: &ProviderAccount,
        request: &DispatchBotRequest,
    ) -> ProviderResult<ProviderSessionHandle> {
        if request.callback_url.scheme() != "https"
            || request.admission_deadline <= Utc::now()
            || request.display_name.trim().is_empty()
            || request.display_name.len() > 100
            || request.max_duration_seconds == 0
        {
            return Err(ProviderError::CreateNotSent);
        }
        let path = format!("v1/operations/{}", request.id.as_uuid());
        let outgoing = self
            .request(account, Method::PUT, &path)
            .await
            .map_err(|_| ProviderError::CreateNotSent)?
            .json(&json!({
                "version": 1,
                "request_id": request.id,
                "meeting_url": request.join_url.provider_value(),
                "display_name": request.display_name,
                "admission_deadline": request.admission_deadline,
                "max_duration_seconds": request.max_duration_seconds,
                "leave_when_alone_seconds": request.leave_when_alone_seconds,
                "callback_url": request.callback_url.as_str(),
            }));
        let response = http::send_create(outgoing).await?;
        if response.status() == StatusCode::UNPROCESSABLE_ENTITY {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Refusal {
                version: u8,
                request_id: MeetingRequestId,
                operation_created: bool,
                bot_created: bool,
            }
            if let Ok(refusal) = http::inspected_json::<Refusal>(response, 4096).await
                && refusal.version == 1
                && refusal.request_id == request.id
                && !refusal.operation_created
                && !refusal.bot_created
            {
                return Err(ProviderError::CreateRejected);
            }
            return Err(ProviderError::OutcomeUnknown);
        }
        if !matches!(response.status(), StatusCode::OK | StatusCode::CREATED) {
            return Err(ProviderError::OutcomeUnknown);
        }
        let summary: WorkerStatus = http::bounded_json(response, MAX_STATUS)
            .await
            .map_err(|_| ProviderError::OutcomeUnknown)?;
        let observation = summary
            .observation()
            .map_err(|_| ProviderError::OutcomeUnknown)?;
        if observation.request != Some(request.id) {
            return Err(ProviderError::OutcomeUnknown);
        }
        Ok(observation.handle)
    }

    async fn lookup_request(
        &self,
        account: &ProviderAccount,
        request: MeetingRequestId,
    ) -> ProviderResult<Option<ProviderObservation>> {
        let outgoing = self
            .request(
                account,
                Method::GET,
                &format!("v1/operations/{}", request.as_uuid()),
            )
            .await?;
        let response = http::send(outgoing).await?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let summary: WorkerStatus = http::bounded_json(response, MAX_STATUS).await?;
        let observation = summary.observation()?;
        if observation.request != Some(request) {
            return Err(ProviderError::OutcomeUnknown);
        }
        Ok(Some(observation))
    }

    async fn status(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<ProviderObservation> {
        let outgoing = self
            .request(
                account,
                Method::GET,
                &format!("v1/sessions/{}", handle.as_uuid()),
            )
            .await?;
        let summary: WorkerStatus =
            http::bounded_json(http::send(outgoing).await?, MAX_STATUS).await?;
        let observation = summary.observation()?;
        if observation.handle != handle {
            return Err(ProviderError::InvalidResponse);
        }
        Ok(observation)
    }

    async fn leave_meeting(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<()> {
        self.cleanup(
            account,
            Method::POST,
            &format!("v1/sessions/{}/leave", handle.as_uuid()),
        )
        .await
    }

    async fn fetch_transcript(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<DiarizedTranscript> {
        let outgoing = self
            .request(
                account,
                Method::GET,
                &format!("v1/sessions/{}/transcript", handle.as_uuid()),
            )
            .await?;
        let transcript: DiarizedTranscript =
            http::bounded_json(http::send(outgoing).await?, MAX_TRANSCRIPT_BYTES).await?;
        transcript.validate()
    }

    async fn delete_provider_media(
        &self,
        account: &ProviderAccount,
        handle: ProviderSessionHandle,
    ) -> ProviderResult<()> {
        self.cleanup(
            account,
            Method::DELETE,
            &format!("v1/sessions/{}/media", handle.as_uuid()),
        )
        .await
    }
}

#[cfg(test)]
impl SelfHostedCaptureDriver {
    pub(crate) fn scripted(base: &str) -> Self {
        Self::for_origin(&url::Url::parse(base).unwrap()).unwrap()
    }
}
