use serde::Serialize;

use crate::{
    adapters::protocols::{
        slack::{SlackWirePayload, egress::SLACK_WIRE_PAYLOAD_VERSION},
        teams::{TEAMS_WIRE_PAYLOAD_VERSION, TeamsWirePayload},
        whatsapp::{WHATSAPP_WIRE_PAYLOAD_VERSION, WhatsAppWirePayload},
    },
    app_error::{AppError, AppResult},
    application::meetings::dispatch::MeetingChatCommand,
    entities::transport::{DeliveryId, ExternalConversationKind, TransportKind},
    transport::{
        ContentDigest, DeliveryKey, InboundEventRecord, MAX_DELIVERY_ATTEMPTS,
        NewBindingNotificationDelivery, NewDelivery, PartIndex, PartKey, RenderedPart,
        TransportPayload,
    },
};

pub(crate) fn notification(
    inbound: &InboundEventRecord,
    command: &MeetingChatCommand,
    text: String,
) -> AppResult<NewBindingNotificationDelivery> {
    let binding = &command.binding;
    let installation_id = inbound.installation_id.ok_or_else(invalid_notification)?;
    let destination = binding.external_endpoint_key.as_str().to_owned();
    let part = match inbound.transport {
        TransportKind::Slack => part(
            inbound.transport,
            SLACK_WIRE_PAYLOAD_VERSION,
            &SlackWirePayload::PostMessage {
                installation_id,
                channel_id: destination,
                thread_ts: Some(command.thread.as_str().to_owned()),
                text,
            },
        )?,
        TransportKind::MicrosoftTeams => {
            let personal = binding.access_grant.as_ref().is_some_and(|grant| {
                grant.external_conversation_kind == ExternalConversationKind::DirectMessage
            });
            part(
                inbound.transport,
                TEAMS_WIRE_PAYLOAD_VERSION,
                &TeamsWirePayload::PostActivity {
                    installation_id,
                    conversation_id: destination,
                    reply_to_id: (!personal).then(|| command.message.as_str().to_owned()),
                    text,
                    plain_text: true,
                    personal,
                },
            )?
        }
        TransportKind::WhatsApp => part(
            inbound.transport,
            WHATSAPP_WIRE_PAYLOAD_VERSION,
            &WhatsAppWirePayload::SendText {
                installation_id,
                binding_id: binding.id,
                phone_number_id: destination,
                recipient_e164: command.author.subject().as_str().to_owned(),
                reply_to_wamid: Some(command.message.as_str().to_owned()),
                body: text,
            },
        )?,
        _ => return Err(invalid_notification()),
    };
    Ok(NewBindingNotificationDelivery {
        id: DeliveryId::random(),
        company_id: inbound.company_id,
        target: binding.target,
        destination_binding_id: binding.id,
        correlation_id: inbound.correlation_id,
        transport: inbound.transport,
        idempotency_key: DeliveryKey::parse(format!("meeting-command:{}", inbound.id))
            .map_err(|_| invalid_notification())?,
        max_attempts: MAX_DELIVERY_ATTEMPTS,
        parts: NewDelivery::frozen_parts(vec![part])?,
    })
}

fn part(transport: TransportKind, version: u16, wire: &impl Serialize) -> AppResult<RenderedPart> {
    let payload =
        TransportPayload::encode(transport, version, wire).map_err(|_| invalid_notification())?;
    let bytes = serde_json::to_vec(wire).map_err(|_| invalid_notification())?;
    Ok(RenderedPart {
        index: PartIndex::new(0),
        key: PartKey::parse("meeting_command").map_err(|_| invalid_notification())?,
        payload,
        digest: ContentDigest::sha256_of(&bytes),
    })
}

fn invalid_notification() -> AppError {
    AppError::Internal("Could not encode the meeting command reply.".into())
}
