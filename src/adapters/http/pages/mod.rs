//! Server-rendered HTML for the whole app.
//!
//! One module per page area; everything is re-exported here so call sites stay
//! `pages::<name>`. Shared chrome (layout, alerts, markdown) lives in [`layout`].

use chrono::{DateTime, Utc};
use pulldown_cmark::{Options, Parser, html};
use std::collections::HashMap;
use uuid::Uuid;

use crate::entities::{
    agent::Agent,
    channel::Channel,
    company::{Company, CompanyModelConnection},
    company_invite::CompanyInvite,
    company_member::{CompanyAccessRole, CompanyMember, CompanyMembership},
    delivery::{DeliveryEntry, DeliveryFilter},
    message::{
        AttachmentMetadata, MessageAudience, MessageDirection, MessageRole, ThreadEntryKind,
    },
    message_view::{EmailReplyContext, MessageAuditView, ThreadMessageView},
    thread::Thread,
    thread_activity::ThreadActivity,
    transport::{DeliveryPartStatus, DeliveryPurpose, DeliveryStatus, TransportKind},
    user::User,
    value_objects::{AvatarUrl, EmailAddress, ModelName},
};
use crate::use_cases::user::{AccountChangeKind, PendingChange};

fn parse_platform_address(
    value: &str,
    app_domain_name: &str,
) -> Option<(crate::entities::value_objects::CompanySlug, String)> {
    crate::adapters::protocols::email::EmailAddressParser::new(app_domain_name)
        .parse_platform_address(value)
}

mod agent_authoring;
mod agent_library_multi_select;
mod agent_settings;
mod agents;
mod attention;
mod auth;
mod avatar_picker;
mod channel_settings;
mod channels;
mod chart;
mod companies;
mod company_departments;
mod company_resend_api;
mod company_settings;
mod company_skills;
mod dashboard;
mod dashboard_query_health;
mod dashboard_runtime;
mod deliveries;
pub(crate) mod department_workspace;
mod fragment;
mod icon;
mod integrations;
mod invite_settings;
mod knowledge;
mod layer_skills;
mod layout;
mod learning;
mod mailbox;
pub(crate) mod meetings;
pub(crate) mod message_visibility;
mod messaging_integrations;
mod model_connection;
mod notifications;
mod onboarding;
mod operator_companies;
mod profile;
mod room_composer;
mod room_settings;
mod room_timeline;
mod run_counts;
mod schedules;
mod simulation;
mod skeleton;
mod team_levels;
mod team_settings;
mod thread_activity;
mod trigger_webhook_signing;
mod triggers;
mod unit_resources;
mod workflow_authoring;
mod workflow_decision;
mod workflow_escalation;
mod workflow_runs;

pub use agent_authoring::*;
pub use agent_library_multi_select::*;
pub use agent_settings::*;
pub use agents::*;
pub use attention::*;
pub use auth::*;
pub use avatar_picker::*;
pub use channel_settings::*;
pub use channels::*;
pub use companies::*;
pub use company_departments::*;
pub use company_resend_api::*;
pub use company_settings::*;
pub use company_skills::*;
pub use dashboard::*;
pub use deliveries::*;
pub use fragment::*;
pub use icon::*;
pub use integrations::*;
pub use invite_settings::*;
pub use knowledge::*;
pub use layer_skills::*;
pub use layout::*;
pub use learning::*;
pub use mailbox::*;
pub use messaging_integrations::*;
pub(crate) use model_connection::*;
pub use notifications::*;
pub use onboarding::*;
pub use operator_companies::*;
pub use profile::*;
pub use room_composer::{RoomComposer, RoomComposerState};
pub use room_settings::*;
pub use room_timeline::{
    RoomPauseScope, room_directory_fragment, room_discussions_panel, room_live_note,
    room_pause_banner,
};
pub(crate) use room_timeline::{room_entry, room_turns_slot};
pub use run_counts::*;
pub use schedules::*;
pub use simulation::*;
pub(crate) use skeleton::{
    LIST_SKELETON, PANE_SKELETON, PANELS_SKELETON, THREAD_COLUMN_SKELETON, THREAD_ROWS_SKELETON,
    panels_placeholder, skeleton_script,
};
pub use team_levels::*;
pub use team_settings::*;
pub use thread_activity::*;
pub use triggers::*;
pub use unit_resources::*;
pub use workflow_authoring::*;
pub use workflow_decision::*;
pub use workflow_escalation::*;
pub use workflow_runs::*;

/// Every timestamp the app stores is UTC. These helpers preserve that instant in a semantic
/// `datetime` attribute; the page shell replaces the UTC fallback text with the reader's local
/// date/time once it reaches their browser.
///
/// Pick by how much precision the reader actually needs: [`format_date`] for things that happened
/// on a day (signups, invites), [`format_date_time`] for things you scan by recency (threads,
/// messages), [`format_time`] for the queue views where seconds matter.
pub(crate) fn format_date(at: DateTime<Utc>) -> String {
    local_time(at, "date", "%b %d, %Y UTC")
}

pub(crate) fn format_date_time(at: DateTime<Utc>) -> String {
    local_time(at, "date-time", "%b %d, %Y %H:%M UTC")
}

pub(crate) fn format_time(at: DateTime<Utc>) -> String {
    local_time(at, "time", "%b %d, %H:%M:%S UTC")
}

/// A UUID shortened to the leading group, which is what identifies it on screen.
///
/// A full UUID is wider than the columns these ids appear in and truncates to an ellipsis anyway;
/// the first group is enough to tell two of them apart at a glance. Callers hand-rolled
/// `&id.to_string()[..8]` at a dozen sites before this existed.
pub(crate) fn short_id(id: Uuid) -> String {
    let mut rendered = id.to_string();
    rendered.truncate(8);
    rendered
}

fn local_time(at: DateTime<Utc>, precision: &str, fallback_format: &str) -> String {
    format!(
        r#"<time datetime="{}" data-local-time="{}">{}</time>"#,
        at.to_rfc3339(),
        precision,
        at.format(fallback_format)
    )
}

/// Converts semantic UTC timestamps after the initial load and after partial HTMX responses.
/// `Intl.DateTimeFormat` deliberately receives no `timeZone`, so it uses the browser's local one.
pub(crate) const LOCAL_TIME_SCRIPT: &str = r##"
        function localizeTimes(root) {
            var scope = root && root.querySelectorAll ? root : document;
            var times = Array.from(scope.querySelectorAll('time[data-local-time]:not([data-localized])'));
            if (scope.matches && scope.matches('time[data-local-time]:not([data-localized])')) {
                times.unshift(scope);
            }
            times.forEach(function (el) {
                var at = new Date(el.dateTime);
                if (Number.isNaN(at.getTime())) return;

                var precision = el.dataset.localTime;
                var options = precision === 'date'
                    ? { year: 'numeric', month: 'short', day: 'numeric' }
                    : precision === 'time'
                        ? { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', second: '2-digit', timeZoneName: 'short' }
                        : { year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit', timeZoneName: 'short' };

                el.textContent = new Intl.DateTimeFormat(undefined, options).format(at);
                el.title = at.toISOString();
                el.dataset.localized = 'true';
            });
        }

        document.addEventListener('DOMContentLoaded', function () { localizeTimes(document); });
        document.addEventListener('htmx:afterSettle', function (event) { localizeTimes(event.target); });
        localizeTimes(document);
"##;

#[cfg(test)]
mod tests;

pub mod local_agents;
pub mod mcp;

/// Render a native agent library validation failure in the same UI shell.
pub(crate) fn agent_library_form_page(body: &str) -> String {
    mailbox::ui_layout("Agent library", body)
}

mod model_usage;
pub use model_usage::model_usage_page;

pub mod company_memory;
pub mod company_typesafe;

#[cfg(test)]
mod team_level_tests;

pub(crate) mod connection_levels;

pub mod vault;
