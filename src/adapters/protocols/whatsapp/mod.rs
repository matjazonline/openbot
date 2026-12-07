//! WhatsApp Business (Meta Cloud API) adapter (Step 04 of `plan/03-workplace-messaging`).

pub mod client;
pub mod config;
pub mod egress;
pub mod ingress;
pub mod media;
pub mod oauth;
pub mod window;

pub use client::{
    WhatsAppApiError, WhatsAppCloudClient, WhatsAppMediaMetadata, WhatsAppReplyButton,
    WhatsAppSendResponse,
};
pub use config::{
    DEFAULT_WHATSAPP_ALLOWED_MEDIA_HOSTS, DEFAULT_WHATSAPP_GRAPH_API_BASE_URL,
    DEFAULT_WHATSAPP_MAX_MEDIA_BYTES, WhatsAppAppConfig, normalize_e164_phone,
    validate_whatsapp_media_url, validate_whatsapp_numeric_id,
};
pub use egress::{
    FrozenWhatsAppButton, WHATSAPP_WIRE_PAYLOAD_VERSION, WhatsAppEgressClient, WhatsAppRenderer,
    WhatsAppWirePayload, decode_whatsapp_button_id, decode_whatsapp_opaque_data,
    encode_whatsapp_button_id, encode_whatsapp_opaque_data,
};
pub use ingress::WhatsAppInboundDecoder;
pub use media::{
    InboundWhatsAppMediaRef, WhatsAppMediaError, bridge_inbound_whatsapp_media,
    is_allowed_whatsapp_mime,
};
pub use oauth::{
    ConnectWhatsAppInstallationRequest, WhatsAppBindingRequest, WhatsAppInstallationService,
};
pub use window::{
    CUSTOMER_CARE_WINDOW_SECS, CustomerCareWindowDecision, CustomerCareWindowGuard,
    WhatsAppBindingTemplates, WhatsAppTemplateSpec,
};
