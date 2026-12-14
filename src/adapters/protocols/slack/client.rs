//! Slack Web API HTTP client built strictly on [`ChatHttpClient`] (`guarded_http`).
//!
//! Classifies both HTTP-level failures and Slack's JSON `{"ok": false, "error": "..."}`
//! responses into explicit [`SlackApiError`] / [`ProviderSendOutcome`] states without leaking
//! credentials.

use std::{collections::BTreeMap, time::Duration};

use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    adapters::{
        protocols::chat_kit::{ChatHttpClient, ChatHttpError, ChatHttpRequest, ChatHttpResponse},
        redaction::redact_text,
    },
    application::workflow::http::{HttpMethod, HttpOrigin, HttpPath},
    entities::transport::FailureClass,
    transport::{
        FailureDetail, ProviderSendOutcome,
        chat_kit::{MIN_RETRY_AFTER, delivery::clamp_retry_after},
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlackApiError {
    Http(ChatHttpError),
    RateLimited {
        retry_after: Duration,
        detail: String,
    },
    AuthRejected {
        code: String,
        detail: String,
    },
    DestinationUnavailable {
        code: String,
        detail: String,
    },
    InvalidPayload {
        code: String,
        detail: String,
    },
    Ambiguous {
        class: FailureClass,
        detail: String,
    },
    /// Slack answered `ok:false` with a code that does not say it acted: nothing was posted,
    /// so the request is safe to retry (finding 01 #7).
    NotApplied {
        code: String,
        detail: String,
    },
}

impl SlackApiError {
    pub fn into_provider_outcome(self) -> ProviderSendOutcome {
        match self {
            Self::Http(error) => error.into_provider_outcome(),
            Self::RateLimited {
                retry_after,
                detail,
            } => ProviderSendOutcome::RetryAfter {
                retry_after: clamp_retry_after(retry_after),
                class: FailureClass::RateLimited,
                detail: safe_detail(&detail),
            },
            Self::AuthRejected { detail, .. } => ProviderSendOutcome::Terminal {
                class: FailureClass::Authentication,
                detail: safe_detail(&detail),
            },
            Self::DestinationUnavailable { detail, .. } => ProviderSendOutcome::Terminal {
                class: FailureClass::DestinationUnavailable,
                detail: safe_detail(&detail),
            },
            Self::InvalidPayload { detail, .. } => ProviderSendOutcome::Terminal {
                class: FailureClass::InvalidPayload,
                detail: safe_detail(&detail),
            },
            Self::Ambiguous { class, detail } => ProviderSendOutcome::OutcomeUnknown {
                class,
                detail: safe_detail(&detail),
            },
            Self::NotApplied { detail, .. } => ProviderSendOutcome::Retryable {
                class: FailureClass::ProviderFault,
                detail: safe_detail(&detail),
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct SlackOAuthTokenResponse {
    pub team_id: String,
    pub team_name: String,
    pub bot_access_token: SecretString,
    pub bot_user_id: String,
    pub app_id: Option<String>,
    pub granted_scopes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlackConversationInfo {
    pub id: String,
    pub name: String,
    pub is_private: bool,
    pub is_im: bool,
    pub is_mpim: bool,
    pub is_shared: bool,
    pub is_ext_shared: bool,
    pub is_org_shared: bool,
    pub is_archived: bool,
    pub num_members: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlackUserProfile {
    pub user_id: String,
    pub display_name: String,
    pub email: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SlackPostMessageRequest {
    pub channel: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_ts: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SlackUpdateMessageRequest {
    pub channel: String,
    pub ts: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Vec<Value>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlackPostMessageResponse {
    pub channel: String,
    pub ts: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SlackHistoryMessage {
    pub ts: String,
    #[serde(default)]
    pub thread_ts: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub bot_id: Option<String>,
    #[serde(default)]
    pub metadata: Option<Value>,
}

#[derive(Clone)]
pub struct SlackApiClient {
    http: ChatHttpClient,
    origin: HttpOrigin,
}

impl SlackApiClient {
    pub fn new(http: ChatHttpClient, origin: HttpOrigin) -> Self {
        Self { http, origin }
    }

    pub fn origin(&self) -> &HttpOrigin {
        &self.origin
    }

    pub async fn oauth_v2_access(
        &self,
        client_id: &str,
        client_secret: &SecretString,
        code: &str,
        redirect_uri: Option<&str>,
    ) -> Result<SlackOAuthTokenResponse, SlackApiError> {
        let mut form = vec![
            ("client_id".to_string(), client_id.to_string()),
            (
                "client_secret".to_string(),
                client_secret.expose_secret().to_string(),
            ),
            ("code".to_string(), code.to_string()),
        ];
        if let Some(uri) = redirect_uri {
            form.push(("redirect_uri".to_string(), uri.to_string()));
        }
        let path = HttpPath::parse("/api/oauth.v2.access").expect("static Slack OAuth path");
        let response = self
            .http
            .send_form(
                ChatHttpRequest {
                    origin: self.origin.clone(),
                    method: HttpMethod::Post,
                    path,
                    headers: BTreeMap::new(),
                    bearer_token: None,
                    json_body: None,
                },
                &form,
            )
            .await
            .map_err(|error| SlackApiError::Http(redact_http_error(error, Some(client_secret))))?;

        #[derive(Deserialize)]
        struct RawTeam {
            id: String,
            #[serde(default)]
            name: String,
        }
        #[derive(Deserialize)]
        struct RawOAuth {
            ok: bool,
            #[serde(default)]
            error: Option<String>,
            #[serde(default)]
            access_token: Option<String>,
            #[serde(default)]
            bot_user_id: Option<String>,
            #[serde(default)]
            app_id: Option<String>,
            #[serde(default)]
            scope: Option<String>,
            #[serde(default)]
            team: Option<RawTeam>,
        }

        let parsed: RawOAuth = decode_json(&response, Some(client_secret))?;
        if !parsed.ok {
            return Err(classify_slack_error(
                parsed.error.as_deref().unwrap_or("unknown_error"),
                &response,
            ));
        }
        let team = parsed.team.ok_or_else(|| SlackApiError::InvalidPayload {
            code: "missing_team".into(),
            detail: "Slack OAuth response omitted team metadata".into(),
        })?;
        let access_token = parsed
            .access_token
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| SlackApiError::InvalidPayload {
                code: "missing_access_token".into(),
                detail: "Slack OAuth response omitted bot access_token".into(),
            })?;
        let bot_user_id = parsed
            .bot_user_id
            .filter(|id| !id.trim().is_empty())
            .ok_or_else(|| SlackApiError::InvalidPayload {
                code: "missing_bot_user_id".into(),
                detail: "Slack OAuth response omitted bot_user_id".into(),
            })?;
        let granted_scopes = parsed
            .scope
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        let team_name = if team.name.trim().is_empty() {
            team.id.clone()
        } else {
            team.name
        };

        Ok(SlackOAuthTokenResponse {
            team_id: team.id,
            team_name,
            bot_access_token: SecretString::from(access_token),
            bot_user_id,
            app_id: parsed.app_id,
            granted_scopes,
        })
    }

    pub async fn auth_revoke(&self, bot_token: &SecretString) -> Result<(), SlackApiError> {
        let path = HttpPath::parse("/api/auth.revoke").expect("static Slack revoke path");
        let response = self.post_json(path, bot_token, json!({})).await?;
        check_ok_envelope(&response, Some(bot_token))
    }

    pub async fn conversations_info(
        &self,
        bot_token: &SecretString,
        channel_id: &str,
    ) -> Result<SlackConversationInfo, SlackApiError> {
        let query =
            serde_urlencoded::to_string([("channel", channel_id), ("include_num_members", "true")])
                .map_err(|_| SlackApiError::InvalidPayload {
                    code: "invalid_query".into(),
                    detail: "Invalid Slack channel id".into(),
                })?;
        let path = HttpPath::parse(&format!("/api/conversations.info?{query}")).map_err(|_| {
            SlackApiError::InvalidPayload {
                code: "invalid_path".into(),
                detail: "Invalid Slack channel query path".into(),
            }
        })?;
        let response = self.get(path, bot_token).await?;

        #[derive(Deserialize)]
        struct RawChannel {
            id: String,
            #[serde(default)]
            name: String,
            #[serde(default)]
            is_private: bool,
            #[serde(default)]
            is_im: bool,
            #[serde(default)]
            is_mpim: bool,
            #[serde(default)]
            is_shared: bool,
            #[serde(default)]
            is_ext_shared: bool,
            #[serde(default)]
            is_org_shared: bool,
            #[serde(default)]
            is_archived: bool,
            #[serde(default)]
            num_members: Option<usize>,
        }
        #[derive(Deserialize)]
        struct RawResp {
            ok: bool,
            #[serde(default)]
            error: Option<String>,
            #[serde(default)]
            channel: Option<RawChannel>,
        }

        let parsed: RawResp = decode_json(&response, Some(bot_token))?;
        if !parsed.ok {
            return Err(classify_slack_error(
                parsed.error.as_deref().unwrap_or("unknown_error"),
                &response,
            ));
        }
        let ch = parsed
            .channel
            .ok_or_else(|| SlackApiError::InvalidPayload {
                code: "missing_channel".into(),
                detail: "Slack conversations.info response omitted channel object".into(),
            })?;
        Ok(SlackConversationInfo {
            id: ch.id,
            name: ch.name,
            is_private: ch.is_private,
            is_im: ch.is_im,
            is_mpim: ch.is_mpim,
            is_shared: ch.is_shared,
            is_ext_shared: ch.is_ext_shared,
            is_org_shared: ch.is_org_shared,
            is_archived: ch.is_archived,
            num_members: ch.num_members.unwrap_or(0),
        })
    }

    pub async fn users_info(
        &self,
        bot_token: &SecretString,
        user_id: &str,
    ) -> Result<SlackUserProfile, SlackApiError> {
        let query = serde_urlencoded::to_string([("user", user_id)]).map_err(|_| {
            SlackApiError::InvalidPayload {
                code: "invalid_query".into(),
                detail: "Invalid Slack user id".into(),
            }
        })?;
        let path = HttpPath::parse(&format!("/api/users.info?{query}")).map_err(|_| {
            SlackApiError::InvalidPayload {
                code: "invalid_path".into(),
                detail: "Invalid Slack users.info query path".into(),
            }
        })?;
        let response = self.get(path, bot_token).await?;

        #[derive(Deserialize)]
        struct RawProfile {
            #[serde(default)]
            display_name: Option<String>,
            #[serde(default)]
            real_name: Option<String>,
            #[serde(default)]
            email: Option<String>,
        }
        #[derive(Deserialize)]
        struct RawUser {
            id: String,
            #[serde(default)]
            name: Option<String>,
            #[serde(default)]
            profile: Option<RawProfile>,
        }
        #[derive(Deserialize)]
        struct RawResp {
            ok: bool,
            #[serde(default)]
            error: Option<String>,
            #[serde(default)]
            user: Option<RawUser>,
        }

        let parsed: RawResp = decode_json(&response, Some(bot_token))?;
        if !parsed.ok {
            return Err(classify_slack_error(
                parsed.error.as_deref().unwrap_or("unknown_error"),
                &response,
            ));
        }
        let user = parsed.user.ok_or_else(|| SlackApiError::InvalidPayload {
            code: "missing_user".into(),
            detail: "Slack users.info response omitted user object".into(),
        })?;
        let profile = user.profile.as_ref();
        let display_name = profile
            .and_then(|p| p.display_name.as_deref())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                profile
                    .and_then(|p| p.real_name.as_deref())
                    .filter(|s| !s.trim().is_empty())
            })
            .or_else(|| user.name.as_deref().filter(|s| !s.trim().is_empty()))
            .unwrap_or(&user.id)
            .to_string();
        let email = profile
            .and_then(|p| p.email.clone())
            .map(|e| e.trim().to_string())
            .filter(|e| !e.is_empty());

        Ok(SlackUserProfile {
            user_id: user.id,
            display_name,
            email,
        })
    }

    pub async fn chat_post_message(
        &self,
        bot_token: &SecretString,
        request: &SlackPostMessageRequest,
    ) -> Result<SlackPostMessageResponse, SlackApiError> {
        let path = HttpPath::parse("/api/chat.postMessage").expect("static Slack post path");
        let body = serde_json::to_value(request).map_err(|_| SlackApiError::InvalidPayload {
            code: "serialize_failed".into(),
            detail: "Failed to serialize Slack chat.postMessage payload".into(),
        })?;
        let response = self.post_json(path, bot_token, body).await?;
        parse_message_response(&response, Some(bot_token))
    }

    pub async fn chat_update(
        &self,
        bot_token: &SecretString,
        request: &SlackUpdateMessageRequest,
    ) -> Result<SlackPostMessageResponse, SlackApiError> {
        let path = HttpPath::parse("/api/chat.update").expect("static Slack update path");
        let body = serde_json::to_value(request).map_err(|_| SlackApiError::InvalidPayload {
            code: "serialize_failed".into(),
            detail: "Failed to serialize Slack chat.update payload".into(),
        })?;
        let response = self.post_json(path, bot_token, body).await?;
        parse_message_response(&response, Some(bot_token))
    }

    /// Opens a Block Kit modal using a single-use 3-second `trigger_id` (`POST /api/views.open`,
    /// `https://api.slack.com/methods/views.open`).
    pub async fn views_open(
        &self,
        bot_token: &SecretString,
        trigger_id: &str,
        view: &Value,
    ) -> Result<(), SlackApiError> {
        let path = HttpPath::parse("/api/views.open").expect("static Slack views.open path");
        let body = serde_json::json!({
            "trigger_id": trigger_id,
            "view": view,
        });
        let response = self.post_json(path, bot_token, body).await?;
        check_ok_envelope(&response, Some(bot_token))
    }

    /// Posts an ephemeral message response to a verified, host-validated Slack interactivity
    /// `response_url` (`https://api.slack.com/interactivity/handling#message_responses`).
    pub async fn post_response_url(
        &self,
        origin: &HttpOrigin,
        path: &HttpPath,
        body: Value,
    ) -> Result<(), SlackApiError> {
        let capability_secret = SecretString::from(path.as_str().to_string());
        self.http
            .send(ChatHttpRequest {
                origin: origin.clone(),
                method: HttpMethod::Post,
                path: path.clone(),
                headers: BTreeMap::new(),
                bearer_token: None,
                json_body: Some(body),
            })
            .await
            .map_err(|error| {
                SlackApiError::Http(redact_http_error(error, Some(&capability_secret)))
            })?;
        Ok(())
    }

    /// One page of a thread's replies sent at or after `oldest` (a Slack `ts`), oldest first,
    /// with the cursor for the next page when there is one.
    pub async fn conversations_replies(
        &self,
        bot_token: &SecretString,
        channel_id: &str,
        thread_ts: &str,
        window: &SlackHistoryWindow<'_>,
    ) -> Result<SlackHistoryPage, SlackApiError> {
        self.history_page(
            "conversations.replies",
            bot_token,
            &[("channel", channel_id), ("ts", thread_ts)],
            window,
        )
        .await
    }

    /// One page of a channel's messages sent at or after `oldest` (a Slack `ts`), newest first,
    /// with the cursor for the next page when there is one.
    pub async fn conversations_history(
        &self,
        bot_token: &SecretString,
        channel_id: &str,
        window: &SlackHistoryWindow<'_>,
    ) -> Result<SlackHistoryPage, SlackApiError> {
        self.history_page(
            "conversations.history",
            bot_token,
            &[("channel", channel_id)],
            window,
        )
        .await
    }

    async fn history_page(
        &self,
        method: &str,
        bot_token: &SecretString,
        fixed: &[(&str, &str)],
        window: &SlackHistoryWindow<'_>,
    ) -> Result<SlackHistoryPage, SlackApiError> {
        let limit_str = window.limit.clamp(1, 200).to_string();
        let mut params: Vec<(&str, &str)> = fixed.to_vec();
        params.push(("limit", limit_str.as_str()));
        params.push(("include_all_metadata", "true"));
        if let Some(oldest) = window.oldest {
            params.push(("oldest", oldest));
            params.push(("inclusive", "true"));
        }
        if let Some(cursor) = window.cursor {
            params.push(("cursor", cursor));
        }
        let query =
            serde_urlencoded::to_string(&params).map_err(|_| SlackApiError::InvalidPayload {
                code: "invalid_query".into(),
                detail: format!("Invalid {method} query"),
            })?;
        let path = HttpPath::parse(&format!("/api/{method}?{query}")).map_err(|_| {
            SlackApiError::InvalidPayload {
                code: "invalid_path".into(),
                detail: format!("Invalid {method} path"),
            }
        })?;
        let response = self.get(path, bot_token).await?;
        parse_history_messages(&response, Some(bot_token))
    }

    async fn get(
        &self,
        path: HttpPath,
        bot_token: &SecretString,
    ) -> Result<ChatHttpResponse, SlackApiError> {
        self.http
            .send(ChatHttpRequest {
                origin: self.origin.clone(),
                method: HttpMethod::Get,
                path,
                headers: BTreeMap::new(),
                bearer_token: Some(bot_token.clone()),
                json_body: None,
            })
            .await
            .map_err(SlackApiError::Http)
    }

    async fn post_json(
        &self,
        path: HttpPath,
        bot_token: &SecretString,
        body: Value,
    ) -> Result<ChatHttpResponse, SlackApiError> {
        self.http
            .send(ChatHttpRequest {
                origin: self.origin.clone(),
                method: HttpMethod::Post,
                path,
                headers: BTreeMap::new(),
                bearer_token: Some(bot_token.clone()),
                json_body: Some(body),
            })
            .await
            .map_err(SlackApiError::Http)
    }
}

fn decode_json<T: serde::de::DeserializeOwned>(
    response: &ChatHttpResponse,
    secret: Option<&SecretString>,
) -> Result<T, SlackApiError> {
    response
        .json::<T>()
        .map_err(|error| SlackApiError::Ambiguous {
            class: FailureClass::ProviderFault,
            detail: format!(
                "Failed to parse Slack API JSON response: {}",
                redact_text(&error, secret)
            ),
        })
}

fn check_ok_envelope(
    response: &ChatHttpResponse,
    secret: Option<&SecretString>,
) -> Result<(), SlackApiError> {
    #[derive(Deserialize)]
    struct Envelope {
        ok: bool,
        #[serde(default)]
        error: Option<String>,
    }
    let parsed: Envelope = decode_json(response, secret)?;
    if parsed.ok {
        Ok(())
    } else {
        Err(classify_slack_error(
            parsed.error.as_deref().unwrap_or("unknown_error"),
            response,
        ))
    }
}

fn parse_message_response(
    response: &ChatHttpResponse,
    secret: Option<&SecretString>,
) -> Result<SlackPostMessageResponse, SlackApiError> {
    #[derive(Deserialize)]
    struct RawMsgResp {
        ok: bool,
        #[serde(default)]
        error: Option<String>,
        #[serde(default)]
        channel: Option<String>,
        #[serde(default)]
        ts: Option<String>,
    }
    let parsed: RawMsgResp = decode_json(response, secret)?;
    if !parsed.ok {
        return Err(classify_slack_error(
            parsed.error.as_deref().unwrap_or("unknown_error"),
            response,
        ));
    }
    let ts =
        parsed
            .ts
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| SlackApiError::Ambiguous {
                class: FailureClass::ProviderFault,
                detail: "Slack API returned ok=true without message ts".into(),
            })?;
    let channel = parsed.channel.unwrap_or_default();
    Ok(SlackPostMessageResponse { channel, ts })
}

/// Which slice of history to read: messages at or after `oldest`, from `cursor` on.
#[derive(Debug, Clone, Copy)]
pub struct SlackHistoryWindow<'a> {
    pub oldest: Option<&'a str>,
    pub cursor: Option<&'a str>,
    pub limit: usize,
}

/// One page of history and where the next one starts.
#[derive(Debug, Clone)]
pub struct SlackHistoryPage {
    pub messages: Vec<SlackHistoryMessage>,
    pub next_cursor: Option<String>,
}

fn parse_history_messages(
    response: &ChatHttpResponse,
    secret: Option<&SecretString>,
) -> Result<SlackHistoryPage, SlackApiError> {
    #[derive(Deserialize)]
    struct RawMetadata {
        #[serde(default)]
        next_cursor: Option<String>,
    }
    #[derive(Deserialize)]
    struct RawHistory {
        ok: bool,
        #[serde(default)]
        error: Option<String>,
        #[serde(default)]
        messages: Vec<SlackHistoryMessage>,
        #[serde(default)]
        has_more: bool,
        #[serde(default)]
        response_metadata: Option<RawMetadata>,
    }
    let parsed: RawHistory = decode_json(response, secret)?;
    if !parsed.ok {
        return Err(classify_slack_error(
            parsed.error.as_deref().unwrap_or("unknown_error"),
            response,
        ));
    }
    let next_cursor = parsed
        .response_metadata
        .and_then(|metadata| metadata.next_cursor)
        .filter(|cursor| !cursor.trim().is_empty());
    // `has_more` without a cursor still means the window was not read to its end.
    let next_cursor = match (parsed.has_more, next_cursor) {
        (_, Some(cursor)) => Some(cursor),
        (true, None) => Some(String::new()),
        (false, None) => None,
    };
    Ok(SlackHistoryPage {
        messages: parsed.messages,
        next_cursor,
    })
}

fn classify_slack_error(code: &str, response: &ChatHttpResponse) -> SlackApiError {
    match code {
        "ratelimited" => {
            let retry_after = response
                .headers
                .get("retry-after")
                .and_then(|value| {
                    crate::adapters::protocols::chat_kit::http::parse_retry_after(value)
                })
                .unwrap_or(MIN_RETRY_AFTER);
            SlackApiError::RateLimited {
                retry_after: clamp_retry_after(retry_after),
                detail: format!("Slack API rate limited ({code})"),
            }
        }
        "invalid_auth" | "not_authed" | "token_revoked" | "token_expired" | "account_inactive"
        | "missing_scope" | "ekm_access_denied" => SlackApiError::AuthRejected {
            code: code.to_string(),
            detail: format!("Slack authentication error: {code}"),
        },
        "channel_not_found"
        | "is_archived"
        | "not_in_channel"
        | "cant_update_message"
        | "message_not_found"
        | "thread_not_found"
        | "user_not_found" => SlackApiError::DestinationUnavailable {
            code: code.to_string(),
            detail: format!("Slack destination unavailable: {code}"),
        },
        // Terminal payload and `views.open` errors (`https://api.slack.com/methods/views.open`).
        "msg_too_long"
        | "no_text"
        | "invalid_blocks"
        | "invalid_blocks_format"
        | "invalid_arguments"
        | "invalid_code"
        | "code_already_used"
        | "bad_redirect_uri"
        | "expired_trigger_id"
        | "invalid_trigger_id"
        | "trigger_exchanged"
        | "view_too_large" => SlackApiError::InvalidPayload {
            code: code.to_string(),
            detail: format!("Slack rejected payload: {code}"),
        },
        // Slack documents these as possibly partly applied: reconcile before any retry.
        "internal_error" | "fatal_error" | "service_unavailable" => SlackApiError::Ambiguous {
            class: FailureClass::ProviderFault,
            detail: format!("Slack API returned ambiguous error: {code}"),
        },
        // Any other `ok:false` is Slack saying it did not do it.
        _ => SlackApiError::NotApplied {
            code: code.to_string(),
            detail: format!("Slack API refused the request: {code}"),
        },
    }
}

fn redact_http_error(error: ChatHttpError, secret: Option<&SecretString>) -> ChatHttpError {
    match error {
        ChatHttpError::PolicyRefused { detail } => ChatHttpError::PolicyRefused {
            detail: redact_text(&detail, secret),
        },
        ChatHttpError::RateLimited {
            retry_after,
            detail,
        } => ChatHttpError::RateLimited {
            retry_after,
            detail: redact_text(&detail, secret),
        },
        ChatHttpError::AuthRejected { status, detail } => ChatHttpError::AuthRejected {
            status,
            detail: redact_text(&detail, secret),
        },
        ChatHttpError::DestinationUnavailable { status, detail } => {
            ChatHttpError::DestinationUnavailable {
                status,
                detail: redact_text(&detail, secret),
            }
        }
        ChatHttpError::ClientRejected { status, detail } => ChatHttpError::ClientRejected {
            status,
            detail: redact_text(&detail, secret),
        },
        ChatHttpError::BodyTooLarge { limit } => ChatHttpError::BodyTooLarge { limit },
        ChatHttpError::Ambiguous { class, detail } => ChatHttpError::Ambiguous {
            class,
            detail: redact_text(&detail, secret),
        },
        ChatHttpError::Unsent { class, detail } => ChatHttpError::Unsent {
            class,
            detail: redact_text(&detail, secret),
        },
    }
}

fn safe_detail(raw: &str) -> FailureDetail {
    let cleaned: String = raw
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .take(400)
        .collect();
    let trimmed = cleaned.trim();
    let text = if trimmed.is_empty() {
        "Slack API request failed"
    } else {
        trimmed
    };
    FailureDetail::parse(text).unwrap_or_else(|_| {
        FailureDetail::parse("Slack API request failed").expect("static detail")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outcome_of(code: &str) -> ProviderSendOutcome {
        let response = ChatHttpResponse {
            status: 200,
            headers: BTreeMap::new(),
            body: Vec::new(),
        };
        classify_slack_error(code, &response).into_provider_outcome()
    }

    /// Finding 01 #7: `ok:false` means Slack did not post, except the codes Slack documents as
    /// possibly partly applied, which stay unknown for the reconciler.
    #[test]
    fn slack_ok_false_is_retryable_unless_slack_may_have_acted() {
        assert!(matches!(
            outcome_of("some_new_error_code"),
            ProviderSendOutcome::Retryable { .. }
        ));
        for ambiguous in ["internal_error", "fatal_error", "service_unavailable"] {
            assert!(
                matches!(
                    outcome_of(ambiguous),
                    ProviderSendOutcome::OutcomeUnknown { .. }
                ),
                "{ambiguous}"
            );
        }
        assert!(matches!(
            outcome_of("channel_not_found"),
            ProviderSendOutcome::Terminal { .. }
        ));
        assert!(matches!(
            outcome_of("invalid_auth"),
            ProviderSendOutcome::Terminal { .. }
        ));
    }

    #[test]
    fn slack_views_open_trigger_and_view_errors_are_terminal_invalid_payload() {
        let response = ChatHttpResponse {
            status: 200,
            headers: BTreeMap::new(),
            body: Vec::new(),
        };
        for code in [
            "expired_trigger_id",
            "invalid_trigger_id",
            "trigger_exchanged",
            "view_too_large",
        ] {
            let err = classify_slack_error(code, &response);
            assert!(
                matches!(err, SlackApiError::InvalidPayload { .. }),
                "expected InvalidPayload for {code}, got {err:?}"
            );
        }
    }

    #[tokio::test]
    async fn post_response_url_redacts_capability_path_on_network_and_http_errors() {
        use crate::adapters::guarded_http::HttpDestinationPolicy;

        // Bind then drop a loopback listener so the port is guaranteed unused (connection refused).
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let unused_port = listener.local_addr().unwrap().port();
        drop(listener);

        let base_url = format!("http://127.0.0.1:{unused_port}");
        let origin = HttpOrigin::parse(&base_url).unwrap();
        let http = ChatHttpClient::new(
            HttpDestinationPolicy::new([base_url]).expect("valid local test origin"),
        );
        let client = SlackApiClient::new(http, origin.clone());
        let secret_token = "SECRET-RESPONSE-URL-CAPABILITY-987654";
        let secret_path = HttpPath::parse(&format!("/actions/T123/456/{secret_token}")).unwrap();

        let err = client
            .post_response_url(&origin, &secret_path, serde_json::json!({"text": "hi"}))
            .await
            .unwrap_err();
        let formatted = format!("{err:?}");
        assert!(
            !formatted.contains(secret_token),
            "connection error must never leak response_url capability token: {formatted}"
        );
        assert!(
            !formatted.contains(secret_path.as_str()),
            "connection error must never leak response_url path: {formatted}"
        );

        // Also verify HTTP-level error redaction if a server echoes the path in its body.
        let echoed = ChatHttpError::ClientRejected {
            status: 400,
            detail: format!("Bad request for {}", secret_path.as_str()),
        };
        let redacted = redact_http_error(
            echoed,
            Some(&SecretString::from(secret_path.as_str().to_string())),
        );
        let redacted_fmt = format!("{redacted:?}");
        assert!(
            !redacted_fmt.contains(secret_token),
            "HTTP error must redact echoed response_url capability path: {redacted_fmt}"
        );
    }
}
