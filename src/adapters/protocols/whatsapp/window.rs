//! WhatsApp 24-hour customer-care messaging window policy (`CustomerCareWindowGuard`) and
//! binding-level approved Meta Message Template selection.
//!
//! Meta Cloud API rejects free-form messages sent more than 24 hours after the customer's last
//! inbound message. [`CustomerCareWindowGuard`] enforces this rule BEFORE any outbound Cloud API
//! call: inside 24h -> free-form text or Interactive Reply Buttons; outside 24h -> an explicitly
//! configured company-approved Meta Message Template, or deterministic fail-fast
//! [`crate::entities::transport::FailureClass::WindowExpiredTemplateRequired`].

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Meta's strict 24-hour customer-care session window.
pub const CUSTOMER_CARE_WINDOW_SECS: i64 = 24 * 60 * 60;
/// Bounded negative clock-skew tolerance (5 minutes) so cross-node NTP drift never falsely expires
/// an active conversation immediately after an inbound message.
const MAX_NEGATIVE_CLOCK_SKEW_SECS: i64 = 300;

/// One company-approved Meta Message Template configured on a WhatsApp `channel_bindings.metadata`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhatsAppTemplateSpec {
    /// Approved Meta template name (lowercase ASCII alphanumeric and underscores).
    pub name: String,
    /// BCP-47 / Meta language code (e.g., `"en_US"`).
    pub language_code: String,
}

impl WhatsAppTemplateSpec {
    pub fn validate(&self) -> Result<(), String> {
        let name = self.name.trim();
        let lang = self.language_code.trim();
        if name.is_empty()
            || name.len() > 128
            || !name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            return Err(
                "WhatsApp template name must be 1..=128 lowercase alphanumeric/underscore characters."
                    .into(),
            );
        }
        if lang.is_empty()
            || lang.len() > 16
            || !lang
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err("WhatsApp template language_code is invalid.".into());
        }
        Ok(())
    }
}

/// Configured approved templates on a WhatsApp binding, keyed by delivery purpose category.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhatsAppBindingTemplates {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_needed: Option<WhatsAppTemplateSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case_update: Option<WhatsAppTemplateSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_template: Option<WhatsAppTemplateSpec>,
}

impl WhatsAppBindingTemplates {
    pub fn from_binding_metadata(metadata: &Value) -> Self {
        metadata
            .get("templates")
            .and_then(|v| serde_json::from_value::<Self>(v.clone()).ok())
            .unwrap_or_default()
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(t) = &self.approval_needed {
            t.validate()?;
        }
        if let Some(t) = &self.case_update {
            t.validate()?;
        }
        if let Some(t) = &self.default_template {
            t.validate()?;
        }
        Ok(())
    }

    /// Selects the approved template for an out-of-window send.
    pub fn select(&self, is_interactive_approval: bool) -> Option<&WhatsAppTemplateSpec> {
        if is_interactive_approval {
            self.approval_needed
                .as_ref()
                .or(self.default_template.as_ref())
        } else {
            self.case_update.as_ref().or(self.default_template.as_ref())
        }
    }
}

/// Decision produced by [`CustomerCareWindowGuard`] before calling Meta Cloud API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CustomerCareWindowDecision {
    /// Within 24h of the customer's last inbound message: free-form text / interactive buttons ok.
    FreeFormAllowed,
    /// Outside 24h (or no prior inbound customer message): must send this approved Meta template.
    UseApprovedTemplate(WhatsAppTemplateSpec),
    /// Outside 24h and no approved template is configured on the binding: fail fast (zero HTTP).
    WindowExpiredTemplateRequired,
}

/// Pure policy guard enforcing Meta's 24-hour WhatsApp customer-care session window.
#[derive(Debug, Clone, Copy, Default)]
pub struct CustomerCareWindowGuard;

impl CustomerCareWindowGuard {
    pub fn evaluate(
        last_inbound_customer_message_at: Option<DateTime<Utc>>,
        now: DateTime<Utc>,
        templates: &WhatsAppBindingTemplates,
        is_interactive_approval: bool,
    ) -> CustomerCareWindowDecision {
        if let Some(last_at) = last_inbound_customer_message_at {
            let elapsed = now.signed_duration_since(last_at);
            if elapsed >= Duration::seconds(-MAX_NEGATIVE_CLOCK_SKEW_SECS)
                && elapsed < Duration::seconds(CUSTOMER_CARE_WINDOW_SECS)
            {
                return CustomerCareWindowDecision::FreeFormAllowed;
            }
        }
        match templates.select(is_interactive_approval) {
            Some(spec) => CustomerCareWindowDecision::UseApprovedTemplate(spec.clone()),
            None => CustomerCareWindowDecision::WindowExpiredTemplateRequired,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whatsapp_window_guard_allows_inside_24h_and_requires_template_outside_24h() {
        let now = Utc::now();
        let empty = WhatsAppBindingTemplates::default();
        let configured = WhatsAppBindingTemplates {
            approval_needed: Some(WhatsAppTemplateSpec {
                name: "approval_needed".into(),
                language_code: "en_US".into(),
            }),
            case_update: Some(WhatsAppTemplateSpec {
                name: "case_update".into(),
                language_code: "en_US".into(),
            }),
            default_template: None,
        };

        // Inside 24h -> free-form allowed even with no templates.
        assert_eq!(
            CustomerCareWindowGuard::evaluate(Some(now - Duration::hours(23)), now, &empty, false),
            CustomerCareWindowDecision::FreeFormAllowed
        );
        // Exactly at 24h boundary -> expired -> fail fast when no template configured.
        assert_eq!(
            CustomerCareWindowGuard::evaluate(Some(now - Duration::hours(24)), now, &empty, false),
            CustomerCareWindowDecision::WindowExpiredTemplateRequired
        );
        // Never had an inbound message -> expired -> selects approved template when configured.
        assert_eq!(
            CustomerCareWindowGuard::evaluate(None, now, &configured, true),
            CustomerCareWindowDecision::UseApprovedTemplate(WhatsAppTemplateSpec {
                name: "approval_needed".into(),
                language_code: "en_US".into(),
            })
        );
        assert_eq!(
            CustomerCareWindowGuard::evaluate(
                Some(now - Duration::hours(30)),
                now,
                &configured,
                false
            ),
            CustomerCareWindowDecision::UseApprovedTemplate(WhatsAppTemplateSpec {
                name: "case_update".into(),
                language_code: "en_US".into(),
            })
        );
    }
}
