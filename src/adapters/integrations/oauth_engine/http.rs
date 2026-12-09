//! The OAuth engine's bounded HTTP client: token and identity requests with deadlines,
//! cancellation and reply size limits.
use super::*;

#[derive(Debug, Clone, Copy)]
pub(crate) enum OAuthHttpError {
    Cancelled,
    Unavailable,
    Malformed,
}
impl From<OAuthHttpError> for ConnectStatus {
    fn from(error: OAuthHttpError) -> Self {
        match error {
            OAuthHttpError::Cancelled => Self::Cancelled,
            _ => Self::ProviderError,
        }
    }
}

pub(crate) struct OAuthReply {
    pub status: u16,
    pub body: SecretString,
}

/// Bounded, redirect-disabled, no-proxy HTTP client for OAuth token and identity endpoints.
///
/// In production every call traverses [`guarded_http::client`] so SSRF/private-IP egress rules
/// apply uniformly to OAuth token exchanges and identity lookups as well as business API calls.
#[derive(Clone)]
pub(crate) struct OAuthHttpClient {
    policy: HttpDestinationPolicy,
    #[cfg(test)]
    scripted: Option<ScriptedEndpoints>,
}

#[cfg(test)]
#[derive(Clone)]
pub(super) struct ScriptedEndpoints {
    client: reqwest::Client,
    token_url: String,
    identity_url: Option<String>,
}

#[cfg(test)]
impl ScriptedEndpoints {
    /// The scripted loopback client, pinned to `url`'s origin like a production client.
    fn pinned(&self, url: &str) -> Result<guarded_http::PinnedClient, OAuthHttpError> {
        let parsed = url::Url::parse(url).map_err(|_| OAuthHttpError::Malformed)?;
        let origin = HttpOrigin::parse(&parsed.origin().ascii_serialization())
            .map_err(|_| OAuthHttpError::Malformed)?;
        Ok(guarded_http::PinnedClient::for_test(
            self.client.clone(),
            &origin,
        ))
    }
}

impl OAuthHttpClient {
    pub(crate) fn new(policy: HttpDestinationPolicy) -> Self {
        Self {
            policy,
            #[cfg(test)]
            scripted: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn scripted(token_url: String, identity_url: Option<String>) -> Self {
        for endpoint in std::iter::once(&token_url).chain(identity_url.iter()) {
            let url = url::Url::parse(endpoint).expect("valid scripted url");
            assert_eq!(url.scheme(), "http");
            assert_eq!(url.host_str(), Some("127.0.0.1"));
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(std::time::Duration::from_secs(5))
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("scripted oauth http client");
        Self {
            policy: HttpDestinationPolicy::default(),
            scripted: Some(ScriptedEndpoints {
                client,
                token_url,
                identity_url,
            }),
        }
    }

    async fn client_for(
        &self,
        endpoint: &str,
    ) -> Result<(guarded_http::PinnedClient, String), OAuthHttpError> {
        let parsed = url::Url::parse(endpoint).map_err(|_| OAuthHttpError::Malformed)?;
        if parsed.scheme() != "https" {
            return Err(OAuthHttpError::Malformed);
        }
        let origin = HttpOrigin::parse(&parsed.origin().ascii_serialization())
            .map_err(|_| OAuthHttpError::Malformed)?;
        let client = guarded_http::client(&self.policy, &origin)
            .await
            .map_err(|_| OAuthHttpError::Unavailable)?;
        Ok((client, endpoint.to_owned()))
    }

    async fn bounded_client_for(
        &self,
        endpoint: &str,
        deadline: DateTime<Utc>,
        cancel: &CancellationToken,
    ) -> Result<(guarded_http::PinnedClient, String), OAuthHttpError> {
        let remaining = (deadline - Utc::now())
            .to_std()
            .map_err(|_| OAuthHttpError::Unavailable)?;
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(OAuthHttpError::Cancelled),
            _ = tokio::time::sleep(remaining) => Err(OAuthHttpError::Unavailable),
            result = self.client_for(endpoint) => result,
        }
    }

    pub(crate) async fn post_token_form(
        &self,
        endpoint: &str,
        form: &[(&str, &str)],
        basic_auth: Option<(&str, &str)>,
        deadline: DateTime<Utc>,
        cancel: &CancellationToken,
    ) -> Result<OAuthReply, OAuthHttpError> {
        #[cfg(test)]
        let (client, target) = if let Some(scripted) = &self.scripted {
            (
                scripted.pinned(&scripted.token_url)?,
                scripted.token_url.clone(),
            )
        } else {
            self.bounded_client_for(endpoint, deadline, cancel).await?
        };
        #[cfg(not(test))]
        let (client, target) = self.bounded_client_for(endpoint, deadline, cancel).await?;

        let mut req = client
            .post(&target)
            .map_err(|_| OAuthHttpError::Malformed)?
            .header(reqwest::header::ACCEPT, "application/json")
            .header(reqwest::header::USER_AGENT, "OpenBots/1.0")
            .form(form);
        if let Some((user, pass)) = basic_auth {
            let encoded = base64::engine::general_purpose::STANDARD
                .encode(format!("{user}:{pass}").as_bytes());
            req = req.header(reqwest::header::AUTHORIZATION, format!("Basic {encoded}"));
        }
        self.bounded(req, deadline, cancel).await
    }

    pub(crate) async fn get_identity(
        &self,
        endpoint: &str,
        access_token: &str,
        deadline: DateTime<Utc>,
        cancel: &CancellationToken,
    ) -> Result<OAuthReply, OAuthHttpError> {
        #[cfg(test)]
        let (client, target) = if let Some(scripted) = &self.scripted {
            let url = scripted
                .identity_url
                .clone()
                .ok_or(OAuthHttpError::Malformed)?;
            (scripted.pinned(&url)?, url)
        } else {
            self.bounded_client_for(endpoint, deadline, cancel).await?
        };
        #[cfg(not(test))]
        let (client, target) = self.bounded_client_for(endpoint, deadline, cancel).await?;

        let req = client
            .get(&target)
            .map_err(|_| OAuthHttpError::Malformed)?
            .header(reqwest::header::ACCEPT, "application/json")
            .header(reqwest::header::USER_AGENT, "OpenBots/1.0")
            .bearer_auth(access_token);
        self.bounded(req, deadline, cancel).await
    }

    pub(crate) async fn post_identity_graphql(
        &self,
        endpoint: &str,
        access_token: &str,
        query: &str,
        deadline: DateTime<Utc>,
        cancel: &CancellationToken,
    ) -> Result<OAuthReply, OAuthHttpError> {
        #[cfg(test)]
        let (client, target) = if let Some(scripted) = &self.scripted {
            let url = scripted
                .identity_url
                .clone()
                .ok_or(OAuthHttpError::Malformed)?;
            (scripted.pinned(&url)?, url)
        } else {
            self.bounded_client_for(endpoint, deadline, cancel).await?
        };
        #[cfg(not(test))]
        let (client, target) = self.bounded_client_for(endpoint, deadline, cancel).await?;

        let req = client
            .post(&target)
            .map_err(|_| OAuthHttpError::Malformed)?
            .header(reqwest::header::ACCEPT, "application/json")
            .header(reqwest::header::USER_AGENT, "OpenBots/1.0")
            .bearer_auth(access_token)
            .json(&serde_json::json!({ "query": query }));
        self.bounded(req, deadline, cancel).await
    }

    async fn bounded(
        &self,
        request: reqwest::RequestBuilder,
        deadline: DateTime<Utc>,
        cancel: &CancellationToken,
    ) -> Result<OAuthReply, OAuthHttpError> {
        let remaining = (deadline - Utc::now())
            .to_std()
            .map_err(|_| OAuthHttpError::Unavailable)?;
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(OAuthHttpError::Cancelled),
            _ = tokio::time::sleep(remaining) => Err(OAuthHttpError::Unavailable),
            result = read_bounded_reply(request) => result,
        }
    }
}

pub(super) async fn read_bounded_reply(
    request: reqwest::RequestBuilder,
) -> Result<OAuthReply, OAuthHttpError> {
    let mut response = request
        .send()
        .await
        .map_err(|_| OAuthHttpError::Unavailable)?;
    if response
        .content_length()
        .is_some_and(|v| v > MAX_CREDENTIAL_BYTES as u64)
    {
        return Err(OAuthHttpError::Malformed);
    }
    let status = response.status().as_u16();
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| OAuthHttpError::Unavailable)?
    {
        if bytes.len() + chunk.len() > MAX_CREDENTIAL_BYTES {
            return Err(OAuthHttpError::Malformed);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(OAuthReply {
        status,
        body: SecretString::from(String::from_utf8(bytes).map_err(|_| OAuthHttpError::Malformed)?),
    })
}

pub(crate) fn opaque_token(token: &SecretString) -> bool {
    let value = token.expose_secret();
    !value.is_empty()
        && value.len() <= MAX_CREDENTIAL_BYTES
        && value.bytes().all(|b| b.is_ascii_graphic())
}
