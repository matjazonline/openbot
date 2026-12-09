//! WhatsApp Business (Meta Cloud API) HTTP client built strictly on [`ChatHttpClient`]
//! (`guarded_http`). Zero raw `reqwest::Client::new()`.

use std::{collections::BTreeMap, sync::Arc};

use secrecy::SecretString;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    config::{WhatsAppAppConfig, split_url_origin_and_path, validate_whatsapp_numeric_id},
    window::WhatsAppTemplateSpec,
};
use crate::{
    adapters::protocols::chat_kit::{ChatHttpClient, ChatHttpError, ChatHttpRequest},
    application::workflow::http::HttpMethod,
    entities::transport::FailureClass,
    transport::{FailureDetail, ProviderSendOutcome},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WhatsAppApiError {
    Http(ChatHttpError),
    InvalidParameter(String),
    InvalidResponse(String),
}

impl WhatsAppApiError {
    pub fn into_provider_outcome(self) -> ProviderSendOutcome {
        match self {
            Self::Http(err) => err.into_provider_outcome(),
            Self::InvalidParameter(detail) => ProviderSendOutcome::Terminal {
                class: FailureClass::InvalidPayload,
                detail: safe_detail(&detail),
            },
            Self::InvalidResponse(detail) => ProviderSendOutcome::OutcomeUnknown {
                class: FailureClass::ProviderFault,
                detail: safe_detail(&detail),
            },
        }
    }
}

/// How many pages of a business account's phone numbers the ownership probe reads.
pub const MAX_PHONE_NUMBER_PAGES: usize = 5;

/// One of a business account's phone numbers, as Graph lists it.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct BusinessPhoneNumber {
    pub id: String,
    #[serde(default)]
    pub display_phone_number: Option<String>,
}

#[derive(Deserialize)]
struct PhoneNumberPage {
    #[serde(default)]
    data: Vec<BusinessPhoneNumber>,
    #[serde(default)]
    paging: Option<GraphPaging>,
}

#[derive(Deserialize)]
struct GraphPaging {
    #[serde(default)]
    cursors: Option<GraphCursors>,
}

#[derive(Deserialize)]
struct GraphCursors {
    #[serde(default)]
    after: Option<String>,
}

fn page_has_next(cursor: &str) -> bool {
    !cursor.trim().is_empty()
}

#[derive(Debug, Clone)]
pub struct WhatsAppSendResponse {
    pub wamid: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WhatsAppMediaMetadata {
    pub url: String,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub file_size: Option<u64>,
    #[serde(default)]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone)]
pub struct WhatsAppReplyButton {
    /// Encoded action identifier (<= 256 chars per Meta Cloud API).
    pub id: String,
    /// Button title (<= 20 chars per Meta Cloud API).
    pub title: String,
}

#[derive(Deserialize)]
struct CloudMessageResponse {
    #[serde(default)]
    messages: Vec<CloudMessageId>,
}

#[derive(Deserialize)]
struct CloudMessageId {
    id: String,
}

/// Meta WhatsApp Cloud API client strictly routed through [`ChatHttpClient`].
#[derive(Clone)]
pub struct WhatsAppCloudClient {
    http: ChatHttpClient,
    config: Arc<WhatsAppAppConfig>,
}

impl WhatsAppCloudClient {
    pub fn new(http: ChatHttpClient, config: Arc<WhatsAppAppConfig>) -> Self {
        Self { http, config }
    }

    pub fn config(&self) -> &WhatsAppAppConfig {
        &self.config
    }

    /// Sends a free-form text message within an open 24-hour customer-care window.
    pub async fn send_text(
        &self,
        phone_number_id: &str,
        access_token: &SecretString,
        recipient_e164: &str,
        body: &str,
        reply_to_wamid: Option<&str>,
        opaque_correlation: &str,
    ) -> Result<WhatsAppSendResponse, WhatsAppApiError> {
        let mut payload = json!({
            "messaging_product": "whatsapp",
            "recipient_type": "individual",
            "to": recipient_e164,
            "type": "text",
            "text": {
                "preview_url": false,
                "body": body,
            },
            "biz_opaque_callback_data": opaque_correlation,
        });
        if let Some(reply_to) = reply_to_wamid {
            payload["context"] = json!({ "message_id": reply_to });
        }
        self.post_message(phone_number_id, access_token, payload)
            .await
    }

    /// Sends an interactive reply-button message (1..=3 buttons) within an open 24-hour window.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_interactive_buttons(
        &self,
        phone_number_id: &str,
        access_token: &SecretString,
        recipient_e164: &str,
        header_text: Option<&str>,
        body_text: &str,
        buttons: &[WhatsAppReplyButton],
        reply_to_wamid: Option<&str>,
        opaque_correlation: &str,
    ) -> Result<WhatsAppSendResponse, WhatsAppApiError> {
        if buttons.is_empty() || buttons.len() > 3 {
            return Err(WhatsAppApiError::InvalidParameter(
                "WhatsApp interactive reply buttons require 1..=3 buttons.".into(),
            ));
        }
        let btn_json: Vec<Value> = buttons
            .iter()
            .map(|b| {
                let title: String = b.title.trim().chars().take(20).collect();
                let id: String = b.id.trim().chars().take(256).collect();
                json!({
                    "type": "reply",
                    "reply": {
                        "id": id,
                        "title": title,
                    }
                })
            })
            .collect();
        let mut interactive = json!({
            "type": "button",
            "body": { "text": body_text.chars().take(1024).collect::<String>() },
            "action": { "buttons": btn_json },
        });
        if let Some(header) = header_text.map(str::trim).filter(|s| !s.is_empty()) {
            interactive["header"] = json!({
                "type": "text",
                "text": header.chars().take(60).collect::<String>(),
            });
        }
        let mut payload = json!({
            "messaging_product": "whatsapp",
            "recipient_type": "individual",
            "to": recipient_e164,
            "type": "interactive",
            "interactive": interactive,
            "biz_opaque_callback_data": opaque_correlation,
        });
        if let Some(reply_to) = reply_to_wamid {
            payload["context"] = json!({ "message_id": reply_to });
        }
        self.post_message(phone_number_id, access_token, payload)
            .await
    }

    /// Sends an approved Meta Message Template (valid outside the 24-hour customer-care window).
    pub async fn send_template(
        &self,
        phone_number_id: &str,
        access_token: &SecretString,
        recipient_e164: &str,
        template: &WhatsAppTemplateSpec,
        body_parameter: &str,
        opaque_correlation: &str,
    ) -> Result<WhatsAppSendResponse, WhatsAppApiError> {
        template
            .validate()
            .map_err(WhatsAppApiError::InvalidParameter)?;
        // Meta template text parameters reject newlines, tabs, empty strings, and 4+ consecutive spaces.
        let collapsed: String = body_parameter
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let clipped_param: String = collapsed.chars().take(1000).collect();
        let final_param = if clipped_param.is_empty() {
            "-".to_string()
        } else {
            clipped_param
        };
        let payload = json!({
            "messaging_product": "whatsapp",
            "recipient_type": "individual",
            "to": recipient_e164,
            "type": "template",
            "template": {
                "name": template.name,
                "language": { "code": template.language_code },
                "components": [
                    {
                        "type": "body",
                        "parameters": [
                            { "type": "text", "text": final_param }
                        ]
                    }
                ]
            },
            "biz_opaque_callback_data": opaque_correlation,
        });
        self.post_message(phone_number_id, access_token, payload)
            .await
    }

    /// Resolves Meta Graph API media metadata (`GET /{media_id}`).
    /// Looks `phone_number_id` up among the phone numbers of `waba_id`, as `access_token` sees
    /// them. Graph lists a business account's numbers only to a token with management access to
    /// that account, so finding it proves the caller controls the account (finding 01 #3).
    /// Follows paging for at most [`MAX_PHONE_NUMBER_PAGES`] pages of 100. Returns the number's
    /// `display_phone_number` when found.
    pub async fn find_business_phone_number(
        &self,
        waba_id: &str,
        phone_number_id: &str,
        access_token: &SecretString,
    ) -> Result<Option<BusinessPhoneNumber>, WhatsAppApiError> {
        let waba = validate_whatsapp_numeric_id("waba_id", waba_id)
            .map_err(WhatsAppApiError::InvalidParameter)?;
        let mut after: Option<String> = None;
        for _ in 0..MAX_PHONE_NUMBER_PAGES {
            let mut query = vec![
                ("fields", "id,display_phone_number".to_string()),
                ("limit", "100".to_string()),
            ];
            if let Some(cursor) = &after {
                query.push(("after", cursor.clone()));
            }
            let query = serde_urlencoded::to_string(&query)
                .map_err(|err| WhatsAppApiError::InvalidParameter(err.to_string()))?;
            let url = format!(
                "{}/{waba}/phone_numbers?{query}",
                self.config.graph_api_base_url
            );
            let (origin, path) =
                split_url_origin_and_path(&url).map_err(WhatsAppApiError::InvalidParameter)?;
            let page: PhoneNumberPage = self
                .http
                .send(ChatHttpRequest {
                    origin,
                    method: HttpMethod::Get,
                    path,
                    headers: BTreeMap::new(),
                    bearer_token: Some(access_token.clone()),
                    json_body: None,
                })
                .await
                .map_err(WhatsAppApiError::Http)?
                .json()
                .map_err(|err| {
                    WhatsAppApiError::InvalidResponse(format!("Invalid phone number list: {err}"))
                })?;
            if let Some(found) = page.data.into_iter().find(|n| n.id == phone_number_id) {
                return Ok(Some(found));
            }
            match page
                .paging
                .and_then(|paging| paging.cursors)
                .and_then(|c| c.after)
            {
                Some(next) if page_has_next(&next) => after = Some(next),
                _ => return Ok(None),
            }
        }
        Ok(None)
    }

    pub async fn get_media_metadata(
        &self,
        media_id: &str,
        access_token: &SecretString,
    ) -> Result<WhatsAppMediaMetadata, WhatsAppApiError> {
        let valid_id = validate_whatsapp_numeric_id("media_id", media_id)
            .map_err(WhatsAppApiError::InvalidParameter)?;
        let url = format!("{}/{}", self.config.graph_api_base_url, valid_id);
        let (origin, path) =
            split_url_origin_and_path(&url).map_err(WhatsAppApiError::InvalidParameter)?;
        let resp = self
            .http
            .send(ChatHttpRequest {
                origin,
                method: HttpMethod::Get,
                path,
                headers: BTreeMap::new(),
                bearer_token: Some(access_token.clone()),
                json_body: None,
            })
            .await
            .map_err(WhatsAppApiError::Http)?;
        resp.json::<WhatsAppMediaMetadata>().map_err(|err| {
            WhatsAppApiError::InvalidResponse(format!("Invalid WhatsApp media metadata: {err}"))
        })
    }

    /// Downloads media bytes from an allowlisted Meta media URL with a hard streaming byte cap.
    pub async fn download_media_bytes(
        &self,
        media_url: &str,
        access_token: &SecretString,
        max_bytes: usize,
    ) -> Result<(Vec<u8>, Option<String>), WhatsAppApiError> {
        let validated = self
            .config
            .validate_media_url(media_url)
            .map_err(WhatsAppApiError::InvalidParameter)?;
        let (origin, path) =
            split_url_origin_and_path(&validated).map_err(WhatsAppApiError::InvalidParameter)?;
        let resp = self
            .http
            .download_bytes(
                ChatHttpRequest {
                    origin,
                    method: HttpMethod::Get,
                    path,
                    headers: BTreeMap::new(),
                    bearer_token: Some(access_token.clone()),
                    json_body: None,
                },
                max_bytes,
            )
            .await
            .map_err(WhatsAppApiError::Http)?;
        let content_type = resp.headers.get("content-type").cloned();
        Ok((resp.body, content_type))
    }

    async fn post_message(
        &self,
        phone_number_id: &str,
        access_token: &SecretString,
        payload: Value,
    ) -> Result<WhatsAppSendResponse, WhatsAppApiError> {
        let valid_phone_id = validate_whatsapp_numeric_id("phone_number_id", phone_number_id)
            .map_err(WhatsAppApiError::InvalidParameter)?;
        let url = format!(
            "{}/{}/messages",
            self.config.graph_api_base_url, valid_phone_id
        );
        let (origin, path) =
            split_url_origin_and_path(&url).map_err(WhatsAppApiError::InvalidParameter)?;
        let resp = self
            .http
            .send(ChatHttpRequest {
                origin,
                method: HttpMethod::Post,
                path,
                headers: BTreeMap::new(),
                bearer_token: Some(access_token.clone()),
                json_body: Some(payload),
            })
            .await
            .map_err(WhatsAppApiError::Http)?;
        let parsed: CloudMessageResponse = resp.json().map_err(|err| {
            WhatsAppApiError::InvalidResponse(format!("Invalid WhatsApp send response: {err}"))
        })?;
        let Some(first) = parsed.messages.into_iter().next() else {
            return Err(WhatsAppApiError::InvalidResponse(
                "WhatsApp send response omitted messages[0].id".into(),
            ));
        };
        if first.id.trim().is_empty() {
            return Err(WhatsAppApiError::InvalidResponse(
                "WhatsApp send response returned empty wamid".into(),
            ));
        }
        Ok(WhatsAppSendResponse { wamid: first.id })
    }
}

fn safe_detail(detail: &str) -> FailureDetail {
    let clean: String = detail
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(crate::transport::delivery::MAX_FAILURE_DETAIL_BYTES)
        .collect();
    let trimmed = clean.trim();
    FailureDetail::parse(if trimmed.is_empty() {
        "WhatsApp Cloud API request failed"
    } else {
        trimmed
    })
    .unwrap_or_else(|_| FailureDetail::parse("WhatsApp Cloud API request failed").unwrap())
}
