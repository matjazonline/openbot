//! Unified `/ui/integrations/messaging` management workspace for Slack, Microsoft Teams,
//! and WhatsApp Business installations, desk bindings (with explicit manager consent),
//! member chat identity linking, and transport health / rate-limit diagnostics.
//!
//! Strictly CSP-safe (zero inline scripts) and escapes every untrusted text/attribute value.

use std::fmt::Write as _;

use uuid::Uuid;

use super::{MailboxUser, UiSection, UiShell, escape_html_text, ui_shell};
use crate::entities::participant::PrincipalIdentity;
use crate::entities::{
    address::AddressTarget,
    channel::Channel,
    company::Company,
    transport::{ChannelBinding, InstallationStatus, IntegrationInstallation, TransportKind},
};

/// Deployment-level readiness and live company delivery diagnostics for workplace messaging.
#[derive(Debug, Clone, Default)]
pub struct MessagingDiagnosticsSummary {
    pub registered_transports: Vec<TransportKind>,
    pub slack_configured: bool,
    pub teams_configured: bool,
    pub whatsapp_configured: bool,
    pub delivered_count: i64,
    pub pending_count: i64,
    pub retryable_count: i64,
    pub rate_limited_count: i64,
    pub outcome_unknown_count: i64,
    pub dead_letter_count: i64,
}

/// View model for `GET /ui/integrations/messaging`.
pub struct MessagingIntegrationsPage<'a> {
    pub user: &'a MailboxUser<'a>,
    pub companies: &'a [Company],
    pub company: &'a Company,
    pub can_manage: bool,
    pub installations: &'a [IntegrationInstallation],
    pub bindings: &'a [ChannelBinding],
    pub channels: &'a [Channel],
    pub diagnostics: Option<&'a MessagingDiagnosticsSummary>,
    pub notice: Option<&'a str>,
    pub error: Option<&'a str>,
    /// A link code just issued to the viewer, shown once.
    pub link_code: Option<&'a LinkCodeView>,
    /// The viewer's linked chat accounts in this company.
    pub linked_accounts: &'a [PrincipalIdentity],
}

/// A chat identity link code just issued to the viewer (finding 01 #2).
#[derive(Debug, Clone)]
pub struct LinkCodeView {
    pub code: String,
    pub transport: TransportKind,
    pub installation_name: String,
    /// The business number to message, for WhatsApp.
    pub whatsapp_number: Option<String>,
}

pub fn messaging_integrations_page(page: &MessagingIntegrationsPage<'_>) -> String {
    let content = messaging_integrations_content(page);
    ui_shell(&UiShell {
        title: "Messaging Integrations",
        user: page.user,
        company: Some(page.company),
        section: UiSection::Companies,
        content: &content,
    })
}

pub fn messaging_integrations_content(page: &MessagingIntegrationsPage<'_>) -> String {
    let mut out = String::with_capacity(8192);
    let company_id = page.company.id;
    let company_name = escape_html_text(&page.company.name);

    let header_actions = if page.can_manage {
        format!(
            r##"<div class="flex flex-wrap items-center gap-2">
    <a class="btn btn-sm btn-ghost" href="/ui/integrations?company_id={company_id}">Integrations catalog</a>
    <a class="btn btn-sm btn-ghost" href="/ui/deliveries?company_id={company_id}">View delivery queue</a>
  </div>"##
        )
    } else {
        format!(
            r##"<div class="flex flex-wrap items-center gap-2">
    <a class="btn btn-sm btn-ghost" href="/ui/integrations?company_id={company_id}">Integrations catalog</a>
  </div>"##
        )
    };
    let subtitle = if page.can_manage {
        format!(
            "Manage Slack, Microsoft Teams, and WhatsApp Business connections, desk bindings, member identity links, and delivery health for <strong>{company_name}</strong>."
        )
    } else {
        format!(
            "Link your Slack, Microsoft Teams, or WhatsApp identity to settle workflow approvals for <strong>{company_name}</strong>."
        )
    };

    let _ = write!(
        out,
        r##"<main id="messaging-integrations" class="min-w-0 flex-1 overflow-y-auto p-6 lg:p-10">
<div class="mx-auto max-w-5xl space-y-6">
<header class="flex flex-wrap items-center justify-between gap-4 border-b border-base-300 pb-4">
  <div>
    <h1 class="text-2xl font-bold">Messaging Integrations</h1>
    <p class="text-sm opacity-70">{subtitle}</p>
  </div>
  {header_actions}
</header>"##,
    );

    if page.companies.len() > 1 {
        out.push_str(
            r##"<nav aria-label="Company switcher" class="flex flex-wrap items-center gap-2 text-sm"><span class="opacity-70">Company:</span>"##,
        );
        for candidate in page.companies {
            let active_class = if candidate.id == company_id {
                "btn btn-xs btn-primary"
            } else {
                "btn btn-xs btn-ghost"
            };
            let _ = write!(
                out,
                r##"<a class="{active_class}" href="/ui/integrations/messaging?company_id={}">{}</a>"##,
                candidate.id,
                escape_html_text(&candidate.name),
            );
        }
        out.push_str("</nav>");
    }

    if let Some(notice) = page.notice {
        let _ = write!(
            out,
            r##"<div role="status" class="alert alert-success text-sm">{}</div>"##,
            escape_html_text(notice)
        );
    }
    if let Some(error) = page.error {
        let _ = write!(
            out,
            r##"<div role="alert" class="alert alert-error text-sm">{}</div>"##,
            escape_html_text(error)
        );
    }

    if page.can_manage {
        if let Some(diagnostics) = page.diagnostics {
            render_diagnostics_section(
                &mut out,
                company_id,
                page.installations,
                page.bindings,
                diagnostics,
            );
            render_installations_section(
                &mut out,
                company_id,
                page.can_manage,
                page.installations,
                diagnostics,
            );
        }
        render_bindings_section(
            &mut out,
            company_id,
            page.can_manage,
            page.installations,
            page.bindings,
            page.channels,
        );
    }
    render_identity_linking_section(&mut out, company_id, page);

    out.push_str("</div></main>");
    out
}

fn render_diagnostics_section(
    out: &mut String,
    company_id: Uuid,
    installations: &[IntegrationInstallation],
    bindings: &[ChannelBinding],
    diag: &MessagingDiagnosticsSummary,
) {
    let active_installs = installations
        .iter()
        .filter(|inst| inst.status == InstallationStatus::Active)
        .count();
    let active_chat_bindings = bindings
        .iter()
        .filter(|b| b.is_active() && b.transport.requires_installation())
        .count();

    let badge = |configured: bool| -> &'static str {
        if configured {
            r##"<span class="badge badge-success badge-sm">Configured</span>"##
        } else {
            r##"<span class="badge badge-ghost badge-sm">Not configured</span>"##
        }
    };

    let registered_list: String = if diag.registered_transports.is_empty() {
        "none".to_string()
    } else {
        diag.registered_transports
            .iter()
            .map(|t| t.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };

    let _ = write!(
        out,
        r##"<section id="messaging-diagnostics" class="rounded-box border border-base-300 p-5 space-y-4">
  <div class="flex flex-wrap items-center justify-between gap-2">
    <h2 class="text-lg font-semibold">Health &amp; Rate-Limit Diagnostics</h2>
    <span class="text-xs font-mono opacity-70">Registered transports: {registered_list}</span>
  </div>
  <div class="grid grid-cols-1 gap-3 md:grid-cols-3">
    <div class="rounded-box border border-base-300 p-3 flex items-center justify-between">
      <span class="font-medium text-sm">Slack</span>{slack_badge}
    </div>
    <div class="rounded-box border border-base-300 p-3 flex items-center justify-between">
      <span class="font-medium text-sm">Microsoft Teams</span>{teams_badge}
    </div>
    <div class="rounded-box border border-base-300 p-3 flex items-center justify-between">
      <span class="font-medium text-sm">WhatsApp Business</span>{wa_badge}
    </div>
  </div>
  <div class="grid grid-cols-2 gap-3 md:grid-cols-2 text-sm">
    <div class="rounded-box border border-base-300 p-3">
      <div class="text-xs opacity-70">Active installations</div>
      <div class="text-xl font-bold">{active_installs}</div>
    </div>
    <div class="rounded-box border border-base-300 p-3">
      <div class="text-xs opacity-70">Active chat bindings</div>
      <div class="text-xl font-bold">{active_chat_bindings}</div>
    </div>
    <div class="rounded-box border border-base-300 p-3">
      <div class="text-xs opacity-70">Chat deliveries (delivered / queued)</div>
      <div class="text-xl font-bold">{delivered} / {pending}</div>
    </div>
    <div class="rounded-box border border-base-300 p-3">
      <div class="text-xs opacity-70">Rate-limited / Unconfirmed / Dead letter</div>
      <div class="text-xl font-bold">{rate_limited} / {unknown} / {dead}</div>
    </div>
  </div>
  <p class="text-xs opacity-70">Retryable chat deliveries currently scheduled: {retryable}. Per-installation Retry-After backoff and dead-letter details are auditable in <a class="link" href="/ui/deliveries?company_id={company_id}">Deliveries</a>.</p>
</section>"##,
        registered_list = escape_html_text(&registered_list),
        slack_badge = badge(diag.slack_configured),
        teams_badge = badge(diag.teams_configured),
        wa_badge = badge(diag.whatsapp_configured),
        delivered = diag.delivered_count,
        pending = diag.pending_count,
        rate_limited = diag.rate_limited_count,
        unknown = diag.outcome_unknown_count,
        dead = diag.dead_letter_count,
        retryable = diag.retryable_count,
    );
}

fn render_installations_section(
    out: &mut String,
    company_id: Uuid,
    can_manage: bool,
    installations: &[IntegrationInstallation],
    diag: &MessagingDiagnosticsSummary,
) {
    out.push_str(
        r##"<section id="messaging-installations" class="rounded-box border border-base-300 p-5 space-y-4">
  <h2 class="text-lg font-semibold">Connected Provider Installations</h2>"##,
    );

    if installations.is_empty() {
        out.push_str(
            r##"<p class="text-sm opacity-70">No Slack, Microsoft Teams, or WhatsApp Business installations are connected to this company yet.</p>"##,
        );
    } else {
        out.push_str(r##"<div class="space-y-3">"##);
        for inst in installations {
            let status_badge = match inst.status {
                InstallationStatus::Active => {
                    r##"<span class="badge badge-success badge-sm">active</span>"##
                }
                InstallationStatus::ReauthorizationRequired => {
                    r##"<span class="badge badge-warning badge-sm">reauthorization required</span>"##
                }
                InstallationStatus::Disabled => {
                    r##"<span class="badge badge-warning badge-sm">disabled</span>"##
                }
                InstallationStatus::Revoked => {
                    r##"<span class="badge badge-ghost badge-sm">revoked</span>"##
                }
            };
            let _ = write!(
                out,
                r##"<div class="rounded-box border border-base-300 p-4 flex flex-wrap items-center justify-between gap-3">
      <div class="space-y-1">
        <div class="flex flex-wrap items-center gap-2">
          <span class="font-semibold">{}</span>
          <span class="badge badge-outline badge-sm">{}</span>
          {status_badge}
        </div>
        <div class="text-xs font-mono opacity-70">External tenant: {} &middot; Installation ID: {}</div>
      </div>"##,
                escape_html_text(&inst.display_name),
                escape_html_text(inst.transport.as_str()),
                escape_html_text(inst.external_tenant_key.as_str()),
                inst.id.as_uuid(),
            );
            if can_manage && inst.status != InstallationStatus::Revoked {
                let _ = write!(
                    out,
                    r##"<form method="post" action="/ui/integrations/messaging/installations/{}/disconnect" hx-disabled-elt="find button">
        <input type="hidden" name="company_id" value="{company_id}">
        <button type="submit" class="btn btn-sm btn-error btn-outline">Disconnect</button>
      </form>"##,
                    inst.id.as_uuid(),
                );
            }
            out.push_str("</div>");
        }
        out.push_str("</div>");
    }

    if can_manage {
        let _ = write!(
            out,
            r##"<div class="border-t border-base-300 pt-4 space-y-4">
    <h3 class="text-sm font-semibold">Connect a provider</h3>
    <div class="flex flex-wrap gap-2">
      <form method="post" action="/ui/integrations/messaging/slack/install" hx-disabled-elt="find button">
        <input type="hidden" name="company_id" value="{company_id}">
        <button type="submit" class="btn btn-sm btn-outline">Start Slack OAuth install{slack_hint}</button>
      </form>
      <form method="post" action="/ui/integrations/messaging/teams/install" hx-disabled-elt="find button">
        <input type="hidden" name="company_id" value="{company_id}">
        <button type="submit" class="btn btn-sm btn-outline">Start Microsoft Teams admin consent{teams_hint}</button>
      </form>
    </div>
    <details class="rounded-box border border-base-300 p-4">
      <summary class="cursor-pointer text-sm font-medium">Connect WhatsApp Business Account (Meta Cloud API)</summary>
      <form method="post" action="/ui/integrations/messaging/whatsapp/connect" hx-disabled-elt="find button" class="mt-4 grid grid-cols-1 gap-3 md:grid-cols-2">
        <input type="hidden" name="company_id" value="{company_id}">
        <label class="block text-sm">Display name<input class="input w-full mt-1" name="display_name" maxlength="120" required></label>
        <label class="block text-sm">WABA ID (numeric)<input class="input w-full mt-1 font-mono" name="waba_id" maxlength="64" required></label>
        <label class="block text-sm">Phone Number ID (numeric)<input class="input w-full mt-1 font-mono" name="phone_number_id" maxlength="64" required></label>
        <label class="block text-sm">Display phone number (optional E.164)<input class="input w-full mt-1 font-mono" name="display_phone_number" placeholder="+14155550100" maxlength="32"></label>
        <label class="block text-sm">Permanent System User Access Token<input class="input w-full mt-1" type="password" name="access_token" autocomplete="off" required></label>
        <label class="block text-sm">Meta App Secret<input class="input w-full mt-1" type="password" name="app_secret" autocomplete="off" required></label>
        <label class="block text-sm md:col-span-2">Webhook Verify Token<input class="input w-full mt-1" type="password" name="verify_token" autocomplete="off" required></label>
        <div class="md:col-span-2">
          <p class="text-xs opacity-70 mb-2">All WhatsApp tokens and secrets are sealed at rest with versioned AES-256-GCM (enc:v2) and are never displayed back.</p>
          <button type="submit" class="btn btn-sm btn-primary">Connect WhatsApp Business</button>
        </div>
      </form>
    </details>
  </div>"##,
            slack_hint = if diag.slack_configured {
                ""
            } else {
                " (env not configured)"
            },
            teams_hint = if diag.teams_configured {
                ""
            } else {
                " (env not configured)"
            },
        );
    }

    out.push_str("</section>");
}

fn render_bindings_section(
    out: &mut String,
    company_id: Uuid,
    can_manage: bool,
    installations: &[IntegrationInstallation],
    bindings: &[ChannelBinding],
    channels: &[Channel],
) {
    out.push_str(
        r##"<section id="messaging-bindings" class="rounded-box border border-base-300 p-5 space-y-4">
  <h2 class="text-lg font-semibold">Desk Bindings &amp; Explicit Access Grants</h2>"##,
    );

    let chat_bindings: Vec<&ChannelBinding> = bindings
        .iter()
        .filter(|b| b.transport.requires_installation())
        .collect();

    if chat_bindings.is_empty() {
        out.push_str(
            r##"<p class="text-sm opacity-70">No Slack, Microsoft Teams, or WhatsApp desk bindings are configured yet.</p>"##,
        );
    } else {
        out.push_str(r##"<div class="overflow-x-auto"><table class="table table-sm"><thead><tr><th>Transport</th><th>Desk</th><th>Endpoint</th><th>Policies</th><th>Status</th></tr></thead><tbody>"##);
        for binding in &chat_bindings {
            let desk_label = match binding.target {
                AddressTarget::Desk(desk_id) => channels
                    .iter()
                    .find(|c| c.id == desk_id)
                    .map(|c| c.name.as_str())
                    .unwrap_or("Unknown desk"),
                AddressTarget::Principal(_) => "Principal",
            };
            let _ = write!(
                out,
                r##"<tr>
        <td class="font-mono text-xs">{}</td>
        <td>{}</td>
        <td class="font-mono text-xs">{} ({})</td>
        <td class="text-xs">{} / {}</td>
        <td><span class="badge badge-sm">{}</span></td>
      </tr>"##,
                escape_html_text(binding.transport.as_str()),
                escape_html_text(desk_label),
                escape_html_text(binding.external_endpoint_key.as_str()),
                escape_html_text(&binding.display_label),
                escape_html_text(binding.access_policy.as_str()),
                escape_html_text(binding.delivery_policy.as_str()),
                escape_html_text(binding.status.as_str()),
            );
        }
        out.push_str("</tbody></table></div>");
    }

    let active_installs: Vec<&IntegrationInstallation> = installations
        .iter()
        .filter(|inst| inst.status == InstallationStatus::Active)
        .collect();

    let has_desks = channels.iter().any(|c| !c.is_room());
    if can_manage && !active_installs.is_empty() && has_desks {
        out.push_str(
            r##"<div class="border-t border-base-300 pt-4 space-y-3">
    <h3 class="text-sm font-semibold">Bind a chat conversation or phone number to a desk</h3>
    <div class="alert alert-warning text-xs">
      <span><strong>Explicit access-grant notice:</strong> Binding a chat conversation grants every current and future human member of that conversation permission to read mirrored content and participate in the selected desk. It never grants app UI access and never overrides Members-only desk ACLs for external senders.</span>
    </div>
    <form method="post" action="/ui/integrations/messaging/bindings" hx-disabled-elt="find button" class="grid grid-cols-1 gap-3 md:grid-cols-2">"##,
        );
        let _ = write!(
            out,
            r##"<input type="hidden" name="company_id" value="{company_id}">
      <label class="block text-sm">Installation<select class="select w-full mt-1" name="installation_id" required>"##
        );
        for inst in &active_installs {
            let _ = write!(
                out,
                r##"<option value="{}">{} ({})</option>"##,
                inst.id.as_uuid(),
                escape_html_text(&inst.display_name),
                escape_html_text(inst.transport.as_str()),
            );
        }
        out.push_str(
            r##"</select></label>
      <label class="block text-sm">Desk<select class="select w-full mt-1" name="channel_id" required>"##,
        );
        for channel in channels {
            if !channel.is_room() {
                let _ = write!(
                    out,
                    r##"<option value="{}">{}</option>"##,
                    channel.id,
                    escape_html_text(&channel.name),
                );
            }
        }
        out.push_str(
            r##"</select></label>
      <label class="block text-sm">External conversation / phone number ID<input class="input w-full mt-1 font-mono" name="external_endpoint_key" maxlength="256" required placeholder="C0123456789, 19:...@thread.tacv2, or phone_number_id"></label>
      <label class="block text-sm">Display label<input class="input w-full mt-1" name="display_label" maxlength="120" required placeholder="#ops-support"></label>
      <label class="block text-sm">Delivery policy<select class="select w-full mt-1" name="delivery_policy"><option value="reply_and_initiate">Reply and initiate</option><option value="reply_only">Reply only</option></select></label>
      <label class="block text-sm">Teams service URL (Teams bindings only)<input class="input w-full mt-1 font-mono" name="service_url" maxlength="512" placeholder="https://smba.botframework.com/"></label>
      <label class="md:col-span-2 flex items-start gap-2 text-sm cursor-pointer">
        <input type="checkbox" class="checkbox checkbox-sm mt-0.5" name="consent_confirmed" value="true" required>
        <span>I confirm that I am authorized to grant members of this conversation access to participate in and read mirrored messages from the selected desk.</span>
      </label>
      <div class="md:col-span-2">
        <button type="submit" class="btn btn-sm btn-primary">Confirm access grant &amp; bind desk</button>
      </div>
    </form>
  </div>"##,
        );
    }

    out.push_str("</section>");
}

fn render_identity_linking_section(
    out: &mut String,
    company_id: Uuid,
    page: &MessagingIntegrationsPage<'_>,
) {
    let active_installs: Vec<&IntegrationInstallation> = page
        .installations
        .iter()
        .filter(|inst| inst.status == InstallationStatus::Active)
        .collect();

    out.push_str(
        r##"<section id="messaging-identity-linking" class="rounded-box border border-base-300 p-5 space-y-4">
  <h2 class="text-lg font-semibold">Link Your Chat Account</h2>
  <p class="text-sm opacity-70">Link your Slack, Microsoft Teams or WhatsApp account to your company account so you can settle workflow approvals from chat. You get a one-time code to send, on its own, from that account to the bot in a direct message; the message proves the account is yours. Unlinked chat users can never settle workflow decisions.</p>"##,
    );

    if let Some(issued) = page.link_code {
        render_link_code(out, issued);
    }

    if active_installs.is_empty() {
        out.push_str(
            r##"<p class="text-sm opacity-70">An active Slack, Microsoft Teams, or WhatsApp installation is required before linking a chat account.</p>"##,
        );
    } else {
        let _ = write!(
            out,
            r##"<form method="post" action="/ui/integrations/messaging/identities/link" hx-disabled-elt="find button" class="grid grid-cols-1 gap-3 md:grid-cols-3 items-end">
    <input type="hidden" name="company_id" value="{company_id}">
    <label class="block text-sm md:col-span-2">Installation<select class="select w-full mt-1" name="installation_id" required>"##
        );
        for inst in &active_installs {
            let _ = write!(
                out,
                r##"<option value="{}">{} ({})</option>"##,
                inst.id.as_uuid(),
                escape_html_text(&inst.display_name),
                escape_html_text(inst.transport.as_str()),
            );
        }
        out.push_str(
            r##"</select></label>
    <div><button type="submit" class="btn btn-sm btn-primary w-full">Get a link code</button></div>
  </form>"##,
        );
    }

    if !page.linked_accounts.is_empty() {
        out.push_str(
            r##"<div><h3 class="text-sm font-semibold">Your linked chat accounts</h3><ul class="text-sm list-disc ml-5">"##,
        );
        for account in page.linked_accounts {
            let _ = write!(
                out,
                r##"<li>{} — {} <span class="font-mono opacity-70">{}</span></li>"##,
                escape_html_text(account.transport.as_str()),
                escape_html_text(account.display_label.as_deref().unwrap_or_default()),
                escape_html_text(account.subject.as_str()),
            );
        }
        out.push_str("</ul></div>");
    }

    let _ = write!(
        out,
        r##"<p class="text-xs opacity-70">Account security and email confirmation live on your <a class="link" href="/ui/profile?company_id={company_id}">Profile</a>.</p></section>"##,
    );
}

/// The code, once. `hx-history="false"` keeps it out of htmx's history snapshot in localStorage.
fn render_link_code(out: &mut String, issued: &LinkCodeView) {
    let destination = match issued.transport {
        TransportKind::Slack => {
            "a direct message to the OpenBots app in Slack (Apps → the app → Messages)".to_string()
        }
        TransportKind::MicrosoftTeams => {
            "a personal chat with the OpenBots bot in Teams".to_string()
        }
        TransportKind::WhatsApp => match issued.whatsapp_number.as_deref() {
            Some(number) => format!(
                "a WhatsApp message from your phone to {}",
                escape_html_text(number)
            ),
            None => "a WhatsApp message from your phone to the business number".to_string(),
        },
        TransportKind::Email => "the bot".to_string(),
    };
    let _ = write!(
        out,
        r##"<div id="messaging-link-code" hx-history="false" class="alert alert-info flex-col items-start">
    <p class="text-sm">Send this code, and nothing else, in {destination} for <strong>{installation}</strong>. It works once and expires in 10 minutes. Do not share it: if it shows up in any chat message, email or comment, it stops working.</p>
    <code class="text-lg font-mono select-all">{code}</code>
  </div>"##,
        installation = escape_html_text(&issued.installation_name),
        code = escape_html_text(&issued.code),
    );
}
