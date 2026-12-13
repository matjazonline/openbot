//! Unsubscribe links, the store's prospect-link setting, prospect links and the
//! scanner rule (plan 04). Pure; the adapters apply these under the tenant lock.
use super::{
    Result, invalid,
    profiles::{Identifier, IdentifierKind, ProfileId},
};
use crate::application::{
    catalog::{AdId, LinkWrite, Mutation},
    setup::StoreId,
};
use serde::Deserialize;
use std::time::Duration;
use uuid::Uuid;

/// `List-Unsubscribe-Post` value for RFC 8058 one-click unsubscribe.
pub const ONE_CLICK: &str = "List-Unsubscribe=One-Click";
/// An unsubscribe token: 32 random bytes in unpadded base64url.
pub const TOKEN_LENGTH: usize = 43;

pub fn token_shape(token: &str) -> bool {
    token.len() == TOKEN_LENGTH
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// `POST /v1/unsubscribe-links`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnsubscribeLinkWrite {
    #[serde(default)]
    pub store_id: Option<StoreId>,
    pub profile_id: ProfileId,
    pub identifier: Identifier,
}
impl UnsubscribeLinkWrite {
    /// Only an address a message is sent to can carry an unsubscribe link.
    pub fn normalize(mut self) -> Result<Self> {
        if !matches!(
            self.identifier.kind,
            IdentifierKind::Email | IdentifierKind::Phone
        ) {
            return Err(invalid("identifier_invalid"));
        }
        self.identifier = self.identifier.normalized()?;
        Ok(self)
    }
}

/// `PUT /v1/stores/{id}/prospect-links` (decision D6).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProspectSettingWrite {
    pub enabled: bool,
    #[serde(default)]
    pub acknowledge_legal_basis: bool,
}
impl ProspectSettingWrite {
    /// Turning tracking on needs the explicit legal-basis acknowledgement.
    pub fn normalize(self) -> Result<bool> {
        if self.enabled && !self.acknowledge_legal_basis {
            return Err(invalid("acknowledgement_required"));
        }
        Ok(self.enabled)
    }
}

/// `POST /v1/prospect-links`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProspectLinkWrite {
    #[serde(default)]
    pub store_id: Option<StoreId>,
    pub profile_id: ProfileId,
    pub ad_id: Uuid,
    pub destination: String,
    pub placement: String,
}
impl ProspectLinkWrite {
    /// Destination and placement are validated exactly as for catalog links.
    /// Returns the normalized (destination, placement).
    pub fn normalize(&self, store: StoreId) -> Result<(String, String)> {
        match (Mutation::CreateLink(LinkWrite {
            store_id: store,
            ad_id: AdId(self.ad_id),
            destination: self.destination.clone(),
            placement: self.placement.clone(),
        }))
        .normalize()?
        {
            Mutation::CreateLink(w) => Ok((w.destination, w.placement)),
            _ => unreachable!("normalize keeps the variant"),
        }
    }
}

/// The scanner rule, fixed in code and versioned like the bot classifier. Change
/// it only on measured evidence and record why; a new rule gets a new version.
pub const SCANNER_RULE_VERSION: i16 = 1;
/// Senders create a prospect link just before sending, so a click this soon after
/// creation is most likely a mail security scanner opening it on delivery.
pub const SCANNER_AFTER_CREATION: Duration = Duration::from_secs(120);
/// A scanner opens every link of a message within moments; a person rarely does.
pub const SCANNER_AFTER_SIBLING: Duration = Duration::from_secs(5);

/// Rule v1. `since_creation` is the time from the link's creation to the click;
/// `since_sibling` is the time since the latest click on another prospect link of
/// the same profile, if any. Both boundaries are inclusive.
pub fn scanner_suspected(since_creation: Duration, since_sibling: Option<Duration>) -> bool {
    since_creation <= SCANNER_AFTER_CREATION
        || since_sibling.is_some_and(|d| d <= SCANNER_AFTER_SIBLING)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::crm::Error;

    fn code<T: std::fmt::Debug>(r: Result<T>) -> &'static str {
        match r {
            Err(Error::Rejected { code, .. }) => code,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn attribution_unsubscribe_tokens_and_identifiers_are_shaped() {
        assert!(token_shape(&"a".repeat(43)));
        assert!(token_shape(&format!("{}Z", "_-".repeat(21))));
        assert!(!token_shape(&"a".repeat(42)));
        assert!(!token_shape(&"a".repeat(44)));
        assert!(!token_shape(&format!("{}=", "a".repeat(42))));
        assert!(!token_shape(&format!("{}.", "a".repeat(42))));
        let write = |kind: &str, value: &str| {
            serde_json::from_value::<UnsubscribeLinkWrite>(serde_json::json!({
                "profile_id": Uuid::new_v4(), "identifier": {"kind": kind, "value": value}
            }))
            .unwrap()
            .normalize()
        };
        assert_eq!(
            write("email", " Ana@Acme.COM ").unwrap().identifier.value,
            "ana@acme.com"
        );
        assert_eq!(code(write("domain", "acme.com")), "identifier_invalid");
        assert_eq!(code(write("external", "crm:1")), "identifier_invalid");
        assert_eq!(code(write("email", "not an address")), "identifier_invalid");
    }

    #[test]
    fn attribution_prospect_settings_need_the_acknowledgement_to_enable() {
        let w = |enabled, ack| ProspectSettingWrite {
            enabled,
            acknowledge_legal_basis: ack,
        };
        assert_eq!(code(w(true, false).normalize()), "acknowledgement_required");
        assert!(w(true, true).normalize().unwrap());
        assert!(!w(false, false).normalize().unwrap());
        assert!(!w(false, true).normalize().unwrap());
    }

    #[test]
    fn attribution_prospect_links_scanner_rule_boundaries() {
        let s = Duration::from_secs;
        assert!(scanner_suspected(s(0), None));
        assert!(
            scanner_suspected(s(120), None),
            "creation boundary inclusive"
        );
        assert!(!scanner_suspected(s(121), None));
        assert!(
            scanner_suspected(s(600), Some(s(5))),
            "sibling boundary inclusive"
        );
        assert!(!scanner_suspected(s(600), Some(s(6))));
        assert!(scanner_suspected(s(600), Some(s(0))));
        assert_eq!(SCANNER_RULE_VERSION, 1);
    }
}
