//! Microsoft Teams Bot Framework & Adaptive Cards adapter (Step 03 of `plan/03-workplace-messaging`).

pub mod cards;
pub mod client;
pub mod config;
pub mod egress;
pub mod ingress;
pub mod jwt;
pub mod oauth;

pub use cards::{
    ADAPTIVE_CARD_CONTENT_TYPE, ADAPTIVE_CARD_SCHEMA, ADAPTIVE_CARD_VERSION, TeamsActionData,
    render_adaptive_card, render_settled_adaptive_card,
};
pub use client::{TeamsActivityResponse, TeamsApiError, TeamsBotConnectorClient};
pub use config::{
    DEFAULT_TEAMS_ALLOWED_ISSUERS, DEFAULT_TEAMS_ALLOWED_SERVICE_HOSTS, TeamsAppConfig,
    canonical_teams_tenant_id, validate_teams_jwks_uri, validate_teams_service_url,
};
pub use egress::{TEAMS_WIRE_PAYLOAD_VERSION, TeamsEgressClient, TeamsRenderer, TeamsWirePayload};
pub use ingress::{TeamsInboundDecoder, strip_teams_at_mentions};
pub use jwt::{TeamsJwtClaims, TeamsJwtError, TeamsJwtVerifier};
pub use oauth::{
    ConnectTeamsInstallationRequest, TeamsBindingRequest, TeamsConsentStateCodec,
    TeamsInstallationService, VerifiedTeamsConsentCallback,
};
