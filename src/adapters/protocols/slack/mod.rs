//! Slack workspace transport adapter built on the Step 01 Chat Transport Kit.
//!
//! - [`config`]: deployment-level Slack App configuration (no per-workspace tokens).
//! - [`client`]: guarded HTTP Slack Web API client (`ChatHttpClient` / `guarded_http`).
//! - [`oauth`]: signed OAuth v2 install lifecycle, explicit manager-consent channel bindings,
//!   and explicit member identity linking.
//! - [`blocks`]: Slack `mrkdwn` rendering, Block Kit interactive approval cards, card-refresh
//!   builders, and non-secret reconciliation metadata markers.
//! - [`ingress`]: [`crate::transport::InboundEventDecoder`] for Events API messages and Block Kit
//!   interactivity callbacks.
//! - [`egress`]: [`crate::transport::TransportRenderer`] and [`crate::transport::chat_kit::ChatEgressClient`]
//!   wrapped by [`crate::transport::chat_kit::ChatDeliveryEngine`].

pub mod blocks;
pub mod client;
pub mod config;
pub mod egress;
pub mod ingress;
pub mod oauth;

pub use blocks::{
    SLACK_RECONCILE_EVENT_TYPE, escape_slack_text, markdown_to_slack_mrkdwn,
    render_card_refresh_blocks, render_interactive_prompt_blocks, render_request_changes_modal,
};
pub use client::{
    SlackApiClient, SlackApiError, SlackConversationInfo, SlackHistoryMessage,
    SlackOAuthTokenResponse, SlackPostMessageRequest, SlackPostMessageResponse, SlackUserProfile,
};
pub use config::SlackAppConfig;
pub use egress::{SlackEgressClient, SlackRenderer, SlackWirePayload};
pub use ingress::SlackInboundDecoder;
pub use oauth::{
    SlackBindingRequest, SlackInstallationService, SlackOAuthState, SlackOAuthStateCodec,
};
