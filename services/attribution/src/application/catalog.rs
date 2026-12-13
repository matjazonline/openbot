//! Normalized campaign/ad/link commands and immutable click identity.
use super::{
    identity::{Failure, Result},
    ids::entity_id,
    setup::{StoreId, destination, name},
};
use serde::{Deserialize, Serialize};
entity_id!(CampaignId);
entity_id!(AdId);
entity_id!(LinkId);
entity_id!(ClickId);

fn optional<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}
fn nullable<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<String>, D::Error> {
    Option::<String>::deserialize(d)
}
fn nullable_update<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CampaignWrite {
    pub store_id: StoreId,
    pub name: String,
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    pub automation_link: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CampaignUpdate {
    #[serde(default, deserialize_with = "optional")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "optional")]
    pub enabled: Option<bool>,
    // Absence leaves the link; an explicit null clears it.
    #[serde(
        default,
        deserialize_with = "nullable_update",
        skip_serializing_if = "Option::is_none"
    )]
    pub automation_link: Option<Option<String>>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdWrite {
    pub store_id: StoreId,
    pub campaign_id: CampaignId,
    pub name: String,
    #[serde(deserialize_with = "nullable")]
    pub advertised_product_id: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdUpdate {
    #[serde(default, deserialize_with = "optional")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "optional")]
    pub enabled: Option<bool>,
    // Absence and an explicit clear are different effects and fingerprints.
    #[serde(
        default,
        deserialize_with = "nullable_update",
        skip_serializing_if = "Option::is_none"
    )]
    pub advertised_product_id: Option<Option<String>>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkWrite {
    pub store_id: StoreId,
    pub ad_id: AdId,
    pub destination: String,
    pub placement: String,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkUpdate {
    #[serde(default, deserialize_with = "optional")]
    pub destination: Option<String>,
    #[serde(default, deserialize_with = "optional")]
    pub placement: Option<String>,
    #[serde(default, deserialize_with = "optional")]
    pub enabled: Option<bool>,
}
#[derive(Clone, Serialize)]
pub enum Mutation {
    CreateCampaign(CampaignWrite),
    UpdateCampaign(CampaignId, CampaignUpdate),
    CreateAd(AdWrite),
    UpdateAd(AdId, AdUpdate),
    CreateLink(LinkWrite),
    UpdateLink(LinkId, LinkUpdate),
}
impl Mutation {
    pub fn normalize(mut self) -> Result<Self> {
        match &mut self {
            Self::CreateCampaign(w) => name(&mut w.name, 120)?,
            Self::UpdateCampaign(_, w) => {
                if w.name.is_none() && w.enabled.is_none() && w.automation_link.is_none() {
                    return Err(Failure::Invalid);
                }
                if let Some(n) = &mut w.name {
                    name(n, 120)?;
                }
            }
            Self::CreateAd(w) => {
                name(&mut w.name, 120)?;
                product(w.advertised_product_id.as_deref())?;
            }
            Self::UpdateAd(_, w) => {
                if w.name.is_none() && w.enabled.is_none() && w.advertised_product_id.is_none() {
                    return Err(Failure::Invalid);
                }
                if let Some(n) = &mut w.name {
                    name(n, 120)?;
                }
                if let Some(p) = &w.advertised_product_id {
                    product(p.as_deref())?;
                }
            }
            Self::CreateLink(w) => {
                w.destination = link_destination(&w.destination)?;
                name(&mut w.placement, 120)?;
            }
            Self::UpdateLink(_, w) => {
                if w.destination.is_none() && w.placement.is_none() && w.enabled.is_none() {
                    return Err(Failure::Invalid);
                }
                if let Some(d) = &mut w.destination {
                    *d = link_destination(d)?;
                }
                if let Some(p) = &mut w.placement {
                    name(p, 120)?;
                }
            }
        }
        Ok(self)
    }
    /// Validates a campaign's automation link against the configured Openbot origin
    /// and replaces it with its serialization (plan 05C.3, gate B2 H3).
    pub fn with_openbot(mut self, openbot: &url::Url) -> Result<Self> {
        let link = match &mut self {
            Self::CreateCampaign(w) => w.automation_link.as_mut(),
            Self::UpdateCampaign(_, w) => w.automation_link.as_mut().and_then(Option::as_mut),
            _ => None,
        };
        if let Some(link) = link {
            *link = automation_link(link, openbot)?;
        }
        Ok(self)
    }
    pub fn operation(&self) -> String {
        match self {
            Self::CreateCampaign(_) => "POST /v1/campaigns".into(),
            Self::UpdateCampaign(id, _) => format!("PATCH /v1/campaigns/{}", id.0),
            Self::CreateAd(_) => "POST /v1/ads".into(),
            Self::UpdateAd(id, _) => format!("PATCH /v1/ads/{}", id.0),
            Self::CreateLink(_) => "POST /v1/links".into(),
            Self::UpdateLink(id, _) => format!("PATCH /v1/links/{}", id.0),
        }
    }
    pub fn action(&self) -> &'static str {
        match self {
            Self::CreateCampaign(_) => "campaign.create",
            Self::UpdateCampaign(..) => "campaign.update",
            Self::CreateAd(_) => "ad.create",
            Self::UpdateAd(..) => "ad.update",
            Self::CreateLink(_) => "link.create",
            Self::UpdateLink(..) => "link.update",
        }
    }
    pub fn supplied_store(&self) -> Option<StoreId> {
        match self {
            Self::CreateCampaign(w) => Some(w.store_id),
            Self::CreateAd(w) => Some(w.store_id),
            Self::CreateLink(w) => Some(w.store_id),
            _ => None,
        }
    }
}
/// An automation link is an absolute URL on exactly the configured Openbot origin,
/// without user info or fragment, at most 2,048 bytes as stored. Input with any
/// whitespace or control character is refused before parsing, because the parser
/// would strip or encode it silently.
pub fn automation_link(input: &str, openbot: &url::Url) -> Result<String> {
    if input.is_empty()
        || input.len() > 2048
        || input.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(Failure::Invalid);
    }
    let url = url::Url::parse(input).map_err(|_| Failure::Invalid)?;
    if url.origin() != openbot.origin()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.as_str().len() > 2048
    {
        return Err(Failure::Invalid);
    }
    Ok(url.into())
}
/// Whether a stored link still points at the configured origin; a page hides a
/// link whose origin no longer matches (gate B2 H3).
pub fn automation_link_current(stored: &str, openbot: &url::Url) -> bool {
    url::Url::parse(stored).is_ok_and(|u| u.origin() == openbot.origin())
}
pub fn link_destination(input: &str) -> Result<String> {
    let url = destination(input)?;
    if url.query_pairs().any(|(key, _)| key == "ob_click") {
        return Err(Failure::Invalid);
    }
    Ok(url.into())
}
fn product(value: Option<&str>) -> Result<()> {
    if value.is_some_and(|s| {
        s.is_empty() || s.chars().count() > 128 || s.bytes().any(|b| b <= 32 || b == 127)
    }) {
        return Err(Failure::Invalid);
    }
    Ok(())
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resource {
    Campaigns,
    Ads,
    Links,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Classification {
    pub is_bot: bool,
    pub is_prefetch: bool,
    pub version: i16,
}
/// Heuristic signals only. The adapter supplies at most512 bytes per header;
/// neither these headers nor any visitor address belongs in persistent evidence.
pub fn classify(user_agent: &str, purpose: &str, sec_purpose: &str) -> Classification {
    let bounded = |s: &str| s.chars().take(512).collect::<String>().to_ascii_lowercase();
    let ua = bounded(user_agent);
    Classification {
        is_bot: [
            "bot", "crawler", "spider", "headless", "preview", "curl/", "wget/",
        ]
        .iter()
        .any(|token| ua.contains(token)),
        is_prefetch: bounded(purpose).contains("prefetch")
            || bounded(sec_purpose).contains("prefetch"),
        version: 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn attribution_links_product_clear_has_distinct_normalized_content() {
        let absent: AdUpdate = serde_json::from_str(r#"{"name":"Ad"}"#).unwrap();
        let clear: AdUpdate =
            serde_json::from_str(r#"{"name":"Ad","advertised_product_id":null}"#).unwrap();
        assert_ne!(
            serde_json::to_value(absent).unwrap(),
            serde_json::to_value(clear).unwrap()
        );
        assert!(serde_json::from_str::<AdUpdate>(r#"{"name":null}"#).is_err());
    }
    #[test]
    fn attribution_links_reserved_parameter_and_canonical_expansion_bound() {
        for value in [
            "https://shop.merchant.com/?ob_click=x",
            "https://shop.merchant.com/?%6fb_click=x",
        ] {
            assert!(link_destination(value).is_err());
        }
        let value = format!("https://shop.merchant.com/{}", "é".repeat(700));
        assert!(value.len() < 2048);
        assert!(link_destination(&value).is_err());
        assert_eq!(
            link_destination("https://shop.merchant.com/?x=1&x=2#part").unwrap(),
            "https://shop.merchant.com/?x=1&x=2#part"
        );
    }
}

#[cfg(test)]
mod automation_link_tests {
    use super::*;

    #[test]
    fn attribution_campaigns_automation_link_rule_is_the_configured_origin() {
        let openbot = url::Url::parse("https://openbot.example").unwrap();
        let ok = |s: &str| automation_link(s, &openbot).unwrap();
        let bad = |s: &str| assert!(automation_link(s, &openbot).is_err(), "{s:?}");
        assert_eq!(
            ok("https://openbot.example/runs?workflow=w1"),
            "https://openbot.example/runs?workflow=w1"
        );
        // An explicit default port is the same origin and is stored without it.
        assert_eq!(
            ok("https://openbot.example:443/x"),
            "https://openbot.example/x"
        );
        assert_eq!(ok("HTTPS://OPENBOT.EXAMPLE/x"), "https://openbot.example/x");
        bad("https://openbot.example.evil.test/x");
        bad("https://evil.test/https://openbot.example/");
        bad("http://openbot.example/x");
        bad("https://openbot.example:8443/x");
        bad("https://user:pw@openbot.example/x");
        bad("https://user@openbot.example/x");
        bad("https://openbot.example/x#frag");
        bad("https://openbot.example/a b");
        bad(" https://openbot.example/x");
        bad("https://openbot.example/x\t");
        bad("https://openbot.example/x\u{7}");
        bad("/runs");
        bad("");
        let long = format!("https://openbot.example/{}", "a".repeat(2048));
        bad(&long);
        // Percent-encoding that would push the stored form past the bound is refused.
        let expands = format!("https://openbot.example/{}", "é".repeat(1000));
        assert!(expands.len() <= 2048);
        bad(&expands);
        assert!(automation_link_current(
            "https://openbot.example/x",
            &openbot
        ));
        assert!(!automation_link_current("https://old.example/x", &openbot));
    }
}
