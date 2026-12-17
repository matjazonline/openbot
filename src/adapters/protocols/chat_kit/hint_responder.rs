//! Transport-specific notices to the person who clicked a card (FXC-P01 D5, fix-review D2.2): why
//! their click changed nothing (`InteractiveCallbackOutcome::clicker_notice`).
//!
//! - Slack: posts an ephemeral message to the verified, host-validated `response_url` so only
//!   the user who clicked sees it.
//! - WhatsApp: enqueues a durable `NewBindingNotificationDelivery` (`WhatsAppWirePayload::SendText`)
//!   on the clicked binding, delivered through `WhatsAppEgressClient` + `CustomerCareWindowGuard`
//!   (refused with zero HTTP calls outside the 24h customer-care window).
//! - Microsoft Teams: the invoke HTTP response (`TeamsWebhookVerifier::verify`) is chosen before
//!   settlement, so it says only that the click was received. The outcome follows as a durable
//!   message in a personal chat with the bot; in a channel the refreshed card shows it.

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::json;

use crate::{
    adapters::{
        persistence::{
            PostgresPersistence, delivery::enqueue::insert_binding_notification_delivery_on,
        },
        protocols::{
            slack::{SlackApiClient, SlackAppConfig, ingress::extract_interaction_json},
            teams::{TEAMS_WIRE_PAYLOAD_VERSION, TeamsWirePayload},
            whatsapp::{
                WHATSAPP_WIRE_PAYLOAD_VERSION, WhatsAppWirePayload, config::normalize_e164_phone,
            },
        },
    },
    app_error::{AppError, AppResult},
    application::ports::integration::ChannelBindingPersistence,
    entities::transport::{
        ChannelBinding, DeliveryId, ExternalConversationKind, InteractiveCallback, TransportKind,
    },
    transport::{
        ContentDigest, DeliveryKey, InboundEventRecord, MAX_DELIVERY_ATTEMPTS,
        NewBindingNotificationDelivery, NewDelivery, PartIndex, PartKey, RenderedPart,
        TransportPayload,
        chat_kit::{InteractiveHintResponder, UNLINKED_ACTOR_APPROVAL_HINT},
    },
};

#[derive(Clone)]
pub struct ChatInteractiveHintResponder {
    slack_config: Arc<SlackAppConfig>,
    slack_api: SlackApiClient,
    persistence: Arc<PostgresPersistence>,
    delivery_wakeups: Option<Arc<tokio::sync::Notify>>,
}

impl ChatInteractiveHintResponder {
    pub fn new(
        slack_config: Arc<SlackAppConfig>,
        slack_api: SlackApiClient,
        persistence: Arc<PostgresPersistence>,
    ) -> Self {
        Self {
            slack_config,
            slack_api,
            persistence,
            delivery_wakeups: None,
        }
    }

    pub fn with_delivery_wakeups(mut self, wakeups: Arc<tokio::sync::Notify>) -> Self {
        self.delivery_wakeups = Some(wakeups);
        self
    }

    async fn send_slack_ephemeral_hint(
        &self,
        event: &InboundEventRecord,
        hint: &'static str,
    ) -> AppResult<()> {
        let payload = extract_interaction_json(event.payload.as_bytes())
            .map_err(|detail| AppError::BadRequest(detail.to_string()))?;
        let Some(response_url) = payload
            .get("response_url")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|url| !url.is_empty())
        else {
            return Ok(());
        };
        let (origin, path) = self
            .slack_config
            .validate_response_url(response_url)
            .map_err(AppError::BadRequest)?;
        self.slack_api
            .post_response_url(
                &origin,
                &path,
                json!({
                    "response_type": "ephemeral",
                    "replace_original": false,
                    "text": hint,
                }),
            )
            .await
            .map_err(|error| {
                AppError::Internal(format!(
                    "Slack response_url ephemeral hint failed ({})",
                    summarize_slack_hint_error(&error)
                ))
            })?;
        Ok(())
    }

    /// The clicked binding, when it is active and of `transport`.
    async fn clicked_binding(
        &self,
        callback: &InteractiveCallback,
        transport: TransportKind,
    ) -> AppResult<Option<ChannelBinding>> {
        let binding = self
            .persistence
            .get_binding(callback.company_id, callback.binding_id)
            .await?;
        Ok(binding.filter(|binding| binding.is_active() && binding.transport == transport))
    }

    async fn enqueue_whatsapp_hint(
        &self,
        event: &InboundEventRecord,
        callback: &InteractiveCallback,
        hint: &'static str,
    ) -> AppResult<()> {
        let Some(binding) = self
            .clicked_binding(callback, TransportKind::WhatsApp)
            .await?
        else {
            return Ok(());
        };
        let Some(installation_id) = callback.installation_id.or(binding.installation_id) else {
            return Ok(());
        };
        let recipient_e164 = normalize_e164_phone(callback.actor_identity.subject().as_str())
            .map_err(AppError::BadRequest)?;
        let wire = WhatsAppWirePayload::SendText {
            installation_id,
            binding_id: binding.id,
            phone_number_id: binding.external_endpoint_key.as_str().to_string(),
            recipient_e164,
            reply_to_wamid: Some(callback.external_message_key.as_str().to_string()),
            body: hint.to_string(),
        };
        let payload = TransportPayload::encode(
            TransportKind::WhatsApp,
            WHATSAPP_WIRE_PAYLOAD_VERSION,
            &wire,
        )
        .map_err(|error| AppError::Internal(format!("Failed encoding WhatsApp hint: {error}")))?;
        let bytes =
            serde_json::to_vec(&wire).map_err(|error| AppError::Internal(error.to_string()))?;
        self.enqueue_notice(event, callback, &binding, payload, &bytes)
            .await
    }

    /// Teams has no message only one person sees, so the follow-up goes only to a personal chat
    /// with the bot, whose one reader is the clicker. In a channel the invoke answer stays
    /// neutral and the refreshed card shows the outcome; a channel reply would tell everyone.
    /// Microsoft: <https://learn.microsoft.com/en-us/microsoftteams/platform/bots/how-to/conversations/send-proactive-messages>.
    async fn enqueue_teams_notice(
        &self,
        event: &InboundEventRecord,
        callback: &InteractiveCallback,
        notice: &'static str,
    ) -> AppResult<()> {
        // An unlinked clicker already got this hint in the invoke response, which the webhook
        // can choose before settlement.
        if notice == UNLINKED_ACTOR_APPROVAL_HINT {
            return Ok(());
        }
        let Some(binding) = self
            .clicked_binding(callback, TransportKind::MicrosoftTeams)
            .await?
        else {
            return Ok(());
        };
        let personal = binding.access_grant.as_ref().is_some_and(|grant| {
            grant.external_conversation_kind == ExternalConversationKind::DirectMessage
        });
        if !personal {
            return Ok(());
        }
        let Some(installation_id) = callback.installation_id.or(binding.installation_id) else {
            return Ok(());
        };
        let wire = TeamsWirePayload::PostActivity {
            installation_id,
            conversation_id: binding.external_endpoint_key.as_str().to_string(),
            reply_to_id: None,
            text: notice.to_string(),
            plain_text: true,
            personal: true,
        };
        let payload = TransportPayload::encode(
            TransportKind::MicrosoftTeams,
            TEAMS_WIRE_PAYLOAD_VERSION,
            &wire,
        )
        .map_err(|error| AppError::Internal(format!("Failed encoding Teams notice: {error}")))?;
        let bytes =
            serde_json::to_vec(&wire).map_err(|error| AppError::Internal(error.to_string()))?;
        self.enqueue_notice(event, callback, &binding, payload, &bytes)
            .await
    }

    /// One durable notice per inbound event on the clicked binding.
    async fn enqueue_notice(
        &self,
        event: &InboundEventRecord,
        callback: &InteractiveCallback,
        binding: &ChannelBinding,
        payload: TransportPayload,
        bytes: &[u8],
    ) -> AppResult<()> {
        let delivery_id = DeliveryId::random();
        let part = RenderedPart {
            index: PartIndex::new(0),
            key: PartKey::parse(format!(
                "{}:{}:p0",
                binding.transport.as_str(),
                delivery_id.as_uuid()
            ))
            .map_err(|error| AppError::Internal(error.to_string()))?,
            payload,
            digest: ContentDigest::sha256_of(bytes),
        };
        let idempotency_key = DeliveryKey::parse(format!(
            "notification:clicker-notice:{}",
            event.id.as_uuid()
        ))
        .map_err(|error| AppError::Internal(error.to_string()))?;
        let delivery = NewBindingNotificationDelivery {
            id: delivery_id,
            company_id: callback.company_id,
            target: binding.target,
            destination_binding_id: binding.id,
            correlation_id: event.correlation_id,
            transport: binding.transport,
            idempotency_key,
            max_attempts: MAX_DELIVERY_ATTEMPTS,
            parts: NewDelivery::frozen_parts(vec![part])
                .map_err(|error| AppError::Internal(error.to_string()))?,
        };
        let mut tx = self
            .persistence
            .pool()
            .begin()
            .await
            .map_err(AppError::from)?;
        insert_binding_notification_delivery_on(&mut tx, &delivery).await?;
        tx.commit().await.map_err(AppError::from)?;
        if let Some(wakeups) = &self.delivery_wakeups {
            wakeups.notify_one();
        }
        Ok(())
    }
}

#[async_trait]
impl InteractiveHintResponder for ChatInteractiveHintResponder {
    async fn send_clicker_notice(
        &self,
        event: &InboundEventRecord,
        callback: &InteractiveCallback,
        notice: &'static str,
    ) -> AppResult<()> {
        match event.transport {
            TransportKind::Slack => self.send_slack_ephemeral_hint(event, notice).await,
            TransportKind::WhatsApp => self.enqueue_whatsapp_hint(event, callback, notice).await,
            TransportKind::MicrosoftTeams => {
                self.enqueue_teams_notice(event, callback, notice).await
            }
            TransportKind::Email => Ok(()),
        }
    }
}

fn summarize_slack_hint_error(
    error: &crate::adapters::protocols::slack::SlackApiError,
) -> &'static str {
    use crate::adapters::protocols::chat_kit::ChatHttpError;
    use crate::adapters::protocols::slack::SlackApiError;
    match error {
        SlackApiError::RateLimited { .. }
        | SlackApiError::Http(ChatHttpError::RateLimited { .. }) => "rate_limited",
        SlackApiError::AuthRejected { .. }
        | SlackApiError::Http(ChatHttpError::AuthRejected { .. }) => "auth_rejected",
        SlackApiError::DestinationUnavailable { .. }
        | SlackApiError::Http(ChatHttpError::DestinationUnavailable { .. }) => {
            "destination_unavailable"
        }
        SlackApiError::InvalidPayload { .. }
        | SlackApiError::Http(ChatHttpError::ClientRejected { .. }) => "client_rejected",
        SlackApiError::Http(ChatHttpError::PolicyRefused { .. }) => "policy_refused",
        SlackApiError::Http(ChatHttpError::BodyTooLarge { .. }) => "body_too_large",
        SlackApiError::Ambiguous { .. } | SlackApiError::Http(ChatHttpError::Ambiguous { .. }) => {
            "ambiguous"
        }
        SlackApiError::NotApplied { .. } | SlackApiError::Http(ChatHttpError::Unsent { .. }) => {
            "unsent"
        }
    }
}
