//! Profiles, identifiers, tags and do-not-contact entries: wire types and the one
//! normalization function per identifier kind used by every write and lookup.
use super::{Result, invalid};
use crate::application::{
    ids::entity_id,
    setup::{StoreId, canonical_host},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

entity_id!(ProfileId);

pub const MAX_RESOLVE_IDENTIFIERS: usize = 8;
pub const MAX_CONTACTABILITY_IDENTIFIERS: usize = 32;
pub const MAX_ATTRIBUTE_KEYS: usize = 64;
pub const MAX_ATTRIBUTE_ARRAY: usize = 32;
/// Measured as PostgreSQL renders `jsonb::text`, the same as the table CHECK.
pub const MAX_ATTRIBUTE_BYTES: i32 = 16384;
pub const MAX_TAGS: i64 = 64;
pub const MAX_DISPLAY_NAME: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileKind {
    Person,
    Organization,
}
impl ProfileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Organization => "organization",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentifierKind {
    Email,
    Phone,
    Domain,
    External,
}
impl IdentifierKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Phone => "phone",
            Self::Domain => "domain",
            Self::External => "external",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identifier {
    pub kind: IdentifierKind,
    pub value: String,
}
impl Identifier {
    pub fn normalized(mut self) -> Result<Self> {
        self.value = normalize(self.kind, &self.value)?;
        Ok(self)
    }
}

/// The single normalization entry point. Every write and lookup uses it, so an
/// entry, a lookup and a stored identifier always compare equal byte for byte.
pub fn normalize(kind: IdentifierKind, raw: &str) -> Result<String> {
    if raw.len() > 1024 || raw.chars().any(char::is_control) {
        return Err(invalid("identifier_invalid"));
    }
    let value = match kind {
        IdentifierKind::Email => email(raw)?,
        IdentifierKind::Phone => phone(raw)?,
        IdentifierKind::Domain => {
            canonical_host(raw.trim()).map_err(|_| invalid("identifier_invalid"))?
        }
        IdentifierKind::External => external(raw)?,
    };
    let segment = match kind {
        IdentifierKind::Email => value.split('@').next(),
        IdentifierKind::External => value.split_once(':').map(|(_, v)| v),
        IdentifierKind::Phone | IdentifierKind::Domain => None,
    };
    if segment.is_some_and(secret_shaped) {
        return Err(invalid("identifier_invalid"));
    }
    Ok(value)
}

fn email(raw: &str) -> Result<String> {
    let lowered = raw.trim().to_lowercase();
    let (local, domain) = lowered
        .split_once('@')
        .ok_or(invalid("identifier_invalid"))?;
    if local.is_empty()
        || local.len() > 64
        || !local.bytes().all(|b| {
            b.is_ascii_graphic()
                && !matches!(
                    b,
                    b'@' | b'"'
                        | b'\\'
                        | b'('
                        | b')'
                        | b','
                        | b';'
                        | b':'
                        | b'<'
                        | b'>'
                        | b'['
                        | b']'
                )
        })
        || local.starts_with('.')
        || local.ends_with('.')
        || local.contains("..")
    {
        return Err(invalid("identifier_invalid"));
    }
    let domain = canonical_host(domain).map_err(|_| invalid("identifier_invalid"))?;
    let value = format!("{local}@{domain}");
    if value.len() > 254 {
        return Err(invalid("identifier_invalid"));
    }
    Ok(value)
}

fn phone(raw: &str) -> Result<String> {
    let compact: String = raw
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '.' | '(' | ')'))
        .collect();
    let digits = compact
        .strip_prefix('+')
        .ok_or(invalid("identifier_invalid"))?;
    if !(8..=15).contains(&digits.len())
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || digits.starts_with('0')
    {
        return Err(invalid("identifier_invalid"));
    }
    Ok(compact)
}

fn external(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let (namespace, value) = trimmed
        .split_once(':')
        .ok_or(invalid("identifier_invalid"))?;
    if !token(namespace, 32)
        || value.is_empty()
        || value.len() > 200
        || !value.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(invalid("identifier_invalid"));
    }
    Ok(format!("{namespace}:{value}"))
}

/// `^[a-z][a-z0-9_]{0,max-1}$`, the attribute-key and namespace shape.
pub fn token(value: &str, max: usize) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= max
        && bytes[0].is_ascii_lowercase()
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_')
}

/// Identifiers name people and businesses, never credentials. Checked on the
/// normalized value of an external identifier (after the namespace) and on the
/// local part of an email; domains and phone numbers cannot carry these shapes.
pub fn secret_shaped(segment: &str) -> bool {
    // Specific vendor token prefixes, so ordinary names ("xoxo@", "Eyjólfur") pass.
    const PREFIXES: [&str; 17] = [
        "sk_live_",
        "sk_test_",
        "pk_live_",
        "pk_test_",
        "rk_live_",
        "sk-proj-",
        "sk-ant-",
        "ghp_",
        "gho_",
        "ghs_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxs-",
        "eyJhbGci",
        "eyJ0eXAi",
    ];
    let aws = segment.strip_prefix("AKIA").is_some_and(|rest| {
        rest.len() >= 16
            && rest
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    });
    // This service's own store keys: `ak_` and 43 base64url characters.
    let own = segment.starts_with("ak_") && segment.len() >= 40;
    aws || own || PREFIXES.iter().any(|prefix| segment.starts_with(prefix))
}

/// Shape rules; the byte bound is measured by the database as stored.
pub fn validate_attributes(attributes: &Map<String, Value>) -> Result<()> {
    if attributes.len() > MAX_ATTRIBUTE_KEYS {
        return Err(invalid("attributes_invalid"));
    }
    for (key, value) in attributes {
        if !token(key, 64) {
            return Err(invalid("attributes_invalid"));
        }
        // jsonb cannot store U+0000; refuse it here rather than fail in SQL.
        let valid = match value {
            Value::String(s) => !s.contains('\0'),
            Value::Bool(_) => true,
            Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
            Value::Array(items) => {
                items.len() <= MAX_ATTRIBUTE_ARRAY
                    && items
                        .iter()
                        .all(|item| item.as_str().is_some_and(|s| !s.contains('\0')))
            }
            Value::Null | Value::Object(_) => false,
        };
        if !valid {
            return Err(invalid("attributes_invalid"));
        }
    }
    Ok(())
}

/// Per-key update: `null` removes a key, absent keys are unchanged.
pub fn merge_attributes(
    current: &Map<String, Value>,
    patch: &Map<String, Value>,
) -> Result<Map<String, Value>> {
    let mut merged = current.clone();
    for (key, value) in patch {
        if value.is_null() {
            if !token(key, 64) {
                return Err(invalid("attributes_invalid"));
            }
            merged.remove(key);
        } else {
            merged.insert(key.clone(), value.clone());
        }
    }
    validate_attributes(&merged)?;
    Ok(merged)
}

pub fn tag(value: &str) -> Result<String> {
    let bytes = value.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 64
        || !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        || !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
    {
        return Err(invalid("tag_invalid"));
    }
    Ok(value.to_owned())
}

/// A created profile without a name is named after its first normalized
/// identifier, cut to the display-name bound (identifiers may be 254 bytes).
pub fn default_display_name(identifier: &Identifier) -> String {
    identifier.value.chars().take(MAX_DISPLAY_NAME).collect()
}

pub fn display_name(value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty()
        || value.chars().count() > MAX_DISPLAY_NAME
        || value.chars().any(char::is_control)
    {
        return Err(invalid("display_name_invalid"));
    }
    Ok(value.to_owned())
}

fn nullable<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolveRequest {
    #[serde(default)]
    pub store_id: Option<StoreId>,
    pub identifiers: Vec<Identifier>,
    #[serde(default)]
    pub kind: Option<ProfileKind>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub organization_id: Option<ProfileId>,
    #[serde(default)]
    pub attributes: Option<Map<String, Value>>,
}
impl ResolveRequest {
    /// Normalized, de-duplicated identifiers in a stable order, plus checked fields.
    pub fn normalize(mut self) -> Result<Self> {
        if self.identifiers.is_empty() || self.identifiers.len() > MAX_RESOLVE_IDENTIFIERS {
            return Err(invalid("identifiers_invalid"));
        }
        let mut identifiers = self
            .identifiers
            .into_iter()
            .map(Identifier::normalized)
            .collect::<Result<Vec<_>>>()?;
        identifiers.sort();
        identifiers.dedup();
        self.identifiers = identifiers;
        if let Some(name) = &self.display_name {
            self.display_name = Some(display_name(name)?);
        }
        if let Some(attributes) = &self.attributes {
            validate_attributes(attributes)?;
        }
        if self.organization_id.is_some() && self.kind != Some(ProfileKind::Person) {
            return Err(invalid("organization_invalid"));
        }
        Ok(self)
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileUpdate {
    pub revision: i64,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default, deserialize_with = "nullable")]
    pub organization_id: Option<Option<ProfileId>>,
    #[serde(default)]
    pub attributes: Option<Map<String, Value>>,
}
impl ProfileUpdate {
    pub fn normalize(mut self) -> Result<Self> {
        if self.revision < 1
            || (self.display_name.is_none()
                && self.organization_id.is_none()
                && self.attributes.is_none())
        {
            return Err(invalid("update_invalid"));
        }
        if let Some(name) = &self.display_name {
            self.display_name = Some(display_name(name)?);
        }
        if self
            .attributes
            .as_ref()
            .is_some_and(|attributes| attributes.len() > MAX_ATTRIBUTE_KEYS * 2)
        {
            return Err(invalid("attributes_invalid"));
        }
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuppressionReason {
    Asked,
    Bounced,
    Complaint,
    Operator,
}
impl SuppressionReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Asked => "asked",
            Self::Bounced => "bounced",
            Self::Complaint => "complaint",
            Self::Operator => "operator",
        }
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuppressionWrite {
    #[serde(default)]
    pub store_id: Option<StoreId>,
    pub kind: IdentifierKind,
    pub value: String,
    pub reason: SuppressionReason,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContactabilityRequest {
    #[serde(default)]
    pub store_id: Option<StoreId>,
    pub identifiers: Vec<Identifier>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileQuery {
    pub limit: Option<u16>,
    pub cursor: Option<String>,
    pub store_id: Option<StoreId>,
    pub kind: Option<ProfileKind>,
    pub tag: Option<String>,
    pub identifier_kind: Option<IdentifierKind>,
    pub identifier: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreQuery {
    pub limit: Option<u16>,
    pub cursor: Option<String>,
    pub store_id: Option<StoreId>,
}

pub fn limit(limit: Option<u16>, cursor: Option<&str>) -> Result<i64> {
    let n = limit.unwrap_or(25);
    if !(1..=100).contains(&n) || cursor.is_some_and(|c| c.is_empty() || c.len() > 512) {
        return Err(invalid("pagination_invalid"));
    }
    Ok(i64::from(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribution_profiles_normalize_email_case_whitespace_and_unicode() {
        assert_eq!(
            normalize(IdentifierKind::Email, "  Ana.Novak@Bistro-Ana.SI ").unwrap(),
            "ana.novak@bistro-ana.si"
        );
        assert_eq!(
            normalize(IdentifierKind::Email, "INFO@BÜCHER.de").unwrap(),
            "info@xn--bcher-kva.de"
        );
        // Provider-specific rewriting is never applied.
        assert_eq!(
            normalize(IdentifierKind::Email, "a.b+tag@gmail.com").unwrap(),
            "a.b+tag@gmail.com"
        );
        for bad in [
            "no-at-sign",
            "@shop.com",
            "a@b@shop.com",
            "a b@shop.com",
            ".a@shop.com",
            "a..b@shop.com",
            "a@localhost",
            "a@shop.test",
            "ä@shop.com",
            "a\u{0}@shop.com",
            "a@shop.com\n",
        ] {
            assert!(normalize(IdentifierKind::Email, bad).is_err(), "{bad:?}");
        }
        let long = format!("{}@{}.com", "a".repeat(64), "b".repeat(63));
        assert!(normalize(IdentifierKind::Email, &long).is_ok());
        assert!(normalize(IdentifierKind::Email, &format!("a{long}")).is_err());
    }

    #[test]
    fn attribution_profiles_normalize_phone_domain_and_external() {
        assert_eq!(
            normalize(IdentifierKind::Phone, " +386 (1) 234-56.78 ").unwrap(),
            "+38612345678"
        );
        for bad in [
            "038612345678",
            "+0386123456",
            "+1234567",
            "+1234567890123456",
            "+38a612345678",
            "+386 1\u{2009}234",
        ] {
            assert!(normalize(IdentifierKind::Phone, bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            normalize(IdentifierKind::Domain, " Bistro-Ana.SI ").unwrap(),
            "bistro-ana.si"
        );
        assert_eq!(
            normalize(IdentifierKind::Domain, "BÜCHER.de").unwrap(),
            "xn--bcher-kva.de"
        );
        for bad in [
            "https://shop.com",
            "shop",
            "localhost",
            "shop.com/x",
            "shop .com",
        ] {
            assert!(normalize(IdentifierKind::Domain, bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            normalize(
                IdentifierKind::External,
                "google_place:ChIJN1t_tDeuEmsRUsoyG83frY4"
            )
            .unwrap(),
            "google_place:ChIJN1t_tDeuEmsRUsoyG83frY4"
        );
        for bad in [
            "nonamespace",
            "Google:x",
            "9place:x",
            "place:",
            "place:has space",
            &format!("place:{}", "x".repeat(201)),
            &format!("{}:x", "n".repeat(33)),
            "place:é",
        ] {
            assert!(normalize(IdentifierKind::External, bad).is_err(), "{bad:?}");
        }
        assert!(
            normalize(
                IdentifierKind::External,
                &format!("place:{}", "x".repeat(200))
            )
            .is_ok()
        );
    }

    #[test]
    fn attribution_profiles_normalize_refuses_secret_shaped_values() {
        for secret in [
            "stripe:sk_live_abcdef",
            "key:ak_0123456789abcdefghijklmnopqrstuvwxyzABCD",
            "jwt:eyJhbGciOiJIUzI1NiJ9",
            "gh:ghp_abcdef123",
            "slack:xoxb-123-456",
            "aws:AKIAIOSFODNN7EXAMPLE",
        ] {
            assert!(
                normalize(IdentifierKind::External, secret).is_err(),
                "{secret}"
            );
        }
        assert!(normalize(IdentifierKind::Email, "sk_live_x@shop.com").is_err());
        // Ordinary names and long lower-case or digit-only references are not secrets.
        for ordinary in [
            "xoxo@shop.com",
            "eyjolfur@shop.com",
            "akia@shop.com",
            "sk-design@shop.com",
        ] {
            assert!(
                normalize(IdentifierKind::Email, ordinary).is_ok(),
                "{ordinary}"
            );
        }
        assert!(
            normalize(
                IdentifierKind::External,
                &format!("crm:{}", "a1".repeat(40))
            )
            .is_ok()
        );
        assert!(
            normalize(
                IdentifierKind::External,
                "place:ChIJN1t_tDeuEmsRUsoyG83frY4"
            )
            .is_ok()
        );
        // Long base64-like place IDs are ordinary references, not secrets.
        let place = format!(
            "google_place:Ei{}",
            "Ab3dEf6hIj9kLm2nOp5qRs8tUv1wXy4z".repeat(4)
        );
        assert!(place.len() > 120);
        assert!(normalize(IdentifierKind::External, &place).is_ok());
        assert_eq!(
            normalize(IdentifierKind::Domain, "sk-shop.com").unwrap(),
            "sk-shop.com"
        );
        assert_eq!(
            normalize(IdentifierKind::Domain, "xoxb-shop.com").unwrap(),
            "xoxb-shop.com"
        );
    }

    #[test]
    fn attribution_profiles_normalize_resolve_request_dedupes_and_bounds() {
        let request: ResolveRequest = serde_json::from_value(serde_json::json!({
            "identifiers": [
                {"kind":"email","value":"A@Shop.com"},
                {"kind":"email","value":"a@shop.com "},
                {"kind":"domain","value":"shop.com"}
            ],
            "kind":"organization"
        }))
        .unwrap();
        let request = request.normalize().unwrap();
        assert_eq!(request.identifiers.len(), 2);
        let nine: Vec<_> = (0..9)
            .map(|i| serde_json::json!({"kind":"external","value":format!("ref:{i}")}))
            .collect();
        let request: ResolveRequest =
            serde_json::from_value(serde_json::json!({"identifiers": nine})).unwrap();
        assert!(request.normalize().is_err());
        let request: ResolveRequest =
            serde_json::from_value(serde_json::json!({"identifiers": []})).unwrap();
        assert!(request.normalize().is_err());
        assert!(
            serde_json::from_value::<ResolveRequest>(
                serde_json::json!({"identifiers": [], "company_id": "x"})
            )
            .is_err()
        );
    }

    #[test]
    fn attribution_profiles_normalize_attributes_shape_and_merge() {
        let ok = serde_json::json!({"city":"Ljubljana","website_score":42,"booked":false,"langs":["sl","en"]});
        validate_attributes(ok.as_object().unwrap()).unwrap();
        for bad in [
            serde_json::json!({"City":"x"}),
            serde_json::json!({"9x":"x"}),
            serde_json::json!({"nested":{"a":1}}),
            serde_json::json!({"mixed":["a",1]}),
            serde_json::json!({"nothing":null}),
            serde_json::json!({"long": vec!["a"; 33]}),
            serde_json::json!({"nul":"a\u{0}b"}),
            serde_json::json!({"nul_item":["a\u{0}"]}),
        ] {
            assert!(
                validate_attributes(bad.as_object().unwrap()).is_err(),
                "{bad}"
            );
        }
        let too_many: Map<String, Value> = (0..65)
            .map(|i| (format!("k{i}"), Value::Bool(true)))
            .collect();
        assert!(validate_attributes(&too_many).is_err());
        let merged = merge_attributes(
            ok.as_object().unwrap(),
            serde_json::json!({"city":null,"industry":"food"})
                .as_object()
                .unwrap(),
        )
        .unwrap();
        assert!(!merged.contains_key("city"));
        assert_eq!(merged["industry"], "food");
        assert_eq!(merged["website_score"], 42);
        assert!(
            merge_attributes(
                &merged,
                serde_json::json!({"Bad":null}).as_object().unwrap()
            )
            .is_err()
        );
        assert_eq!(tag("no-booking").unwrap(), "no-booking");
        for bad in ["", "-x", "No", "a b", &"a".repeat(65)] {
            assert!(tag(bad).is_err(), "{bad:?}");
        }
    }
}
