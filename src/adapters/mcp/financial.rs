//! A check-only native peer uses the same pinned network and admission boundaries as MCP.

use super::*;
use crate::application::{
    services::mcp_client::McpRequestAuthority,
    workflow::meta_financial::{CheckAudience, ClaimEnrollment, NativeAuthority, denied},
};

const MAX_REPLY: usize = 1024;

impl HttpMcpClient {
    pub(super) async fn post_financial_audience(
        &self,
        endpoint: &McpEndpoint,
        token: &SecretString,
        expected: &NativeAuthority,
        request: &CheckAudience,
        authority: &dyn McpRequestAuthority,
    ) -> AppResult<()> {
        let url = url::Url::parse(endpoint.as_str()).map_err(|_| denied())?;
        if url.path()
            != format!(
                "/api/marketing/v1/stores/{}/meta/workflow/audience",
                expected.store
            )
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(denied());
        }
        let _permits = self.permits(endpoint).await.map_err(|_| denied())?;
        let client = self.policy.client(endpoint).await.map_err(|_| denied())?;
        authority.check().await.map_err(|_| denied())?;
        let check = async {
            let mut response = client
                .post(url)
                .bearer_auth(token.expose_secret())
                .json(request)
                .send()
                .await
                .map_err(|_| denied())?;
            if let Some(retry) = super::http::retry_after(&response) {
                return Err(AppError::McpPreparationDeferred(retry));
            }
            if !response.status().is_success()
                || response
                    .content_length()
                    .is_some_and(|len| len > MAX_REPLY as u64)
            {
                return Err(denied());
            }
            let mut body = Vec::new();
            while let Some(part) = response.chunk().await.map_err(|_| denied())? {
                if part.len() > MAX_REPLY.saturating_sub(body.len()) {
                    return Err(denied());
                }
                body.extend_from_slice(&part);
            }
            let witness = serde_json::from_slice::<NativeAuthority>(&body).map_err(|_| denied())?;
            if &witness != expected {
                return Err(denied());
            }
            authority.check().await.map_err(|_| denied())
        };
        tokio::select! {
            _ = self.shutdown.cancelled() => Err(denied()),
            result = check => result,
        }
    }

    pub(super) async fn post_financial_enrollment(
        &self,
        endpoint: &McpEndpoint,
        token: &SecretString,
        request: &ClaimEnrollment<'_>,
        authority: &dyn McpRequestAuthority,
    ) -> AppResult<()> {
        let mut url = url::Url::parse(endpoint.as_str()).map_err(|_| denied())?;
        let store = url
            .path()
            .strip_prefix("/api/marketing/v1/stores/")
            .and_then(|path| path.strip_suffix("/meta/workflow/audience"))
            .and_then(|id| id.parse::<uuid::Uuid>().ok())
            .ok_or_else(denied)?;
        if url.query().is_some() || url.fragment().is_some() {
            return Err(denied());
        }
        url.set_path(&format!(
            "/api/marketing/v1/stores/{store}/meta/workflow/enrollments/accept"
        ));
        let target = McpEndpoint::try_from(url.as_str().to_owned()).map_err(|_| denied())?;
        let _permits = self.permits(endpoint).await.map_err(|_| denied())?;
        let client = self.policy.client(&target).await.map_err(|_| denied())?;
        authority.check().await.map_err(|_| denied())?;
        let mut response = client
            .post(url)
            .bearer_auth(token.expose_secret())
            .json(request)
            .send()
            .await
            .map_err(|_| denied())?;
        if !response.status().is_success() || response.content_length().is_some_and(|len| len > 16)
        {
            return Err(denied());
        }
        let mut body = Vec::new();
        while let Some(bytes) = response.chunk().await.map_err(|_| denied())? {
            if bytes.len() > 16usize.saturating_sub(body.len()) {
                return Err(denied());
            }
            body.extend_from_slice(&bytes);
        }
        serde_json::from_slice::<()>(&body).map_err(|_| denied())?;
        authority.check().await.map_err(|_| denied())
    }
}
