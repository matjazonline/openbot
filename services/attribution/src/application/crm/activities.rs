//! Activity types and activities: declarations, property validation and the
//! canonical request fingerprint behind `activity_key` retries. Pure; no SQL.
use super::{
    Result, invalid,
    profiles::{ProfileId, token},
};
use crate::application::{ids::entity_id, setup::StoreId};
use chrono::{DateTime, SecondsFormat, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

entity_id!(ActivityTypeId);
entity_id!(ActivityId);

pub const MAX_PROPERTIES: usize = 32;
pub const MAX_STRING_PROPERTY: u16 = 2000;
/// Measured as PostgreSQL renders `jsonb::text`, the same as the table CHECK.
pub const MAX_PROPERTY_BYTES: i32 = 8192;
pub const MAX_TYPE_NAME: usize = 128;
pub const MAX_ACTIVITY_KEY: usize = 128;
/// Created by the service for prospect links (plan 04); callers cannot declare it.
pub const RESERVED_TYPE: &str = "link.clicked";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    Outbound,
    Inbound,
    Internal,
}
impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Outbound => "outbound",
            Self::Inbound => "inbound",
            Self::Internal => "internal",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PropertyType {
    String,
    Number,
    Boolean,
    Timestamp,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropertyDecl {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: PropertyType,
    #[serde(default)]
    pub required: bool,
    /// Strings only, 1–2000 bytes; defaults to 2000 for strings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u16>,
}

/// `^[a-z][a-z0-9_]*(\.[a-z][a-z0-9_]*){1,3}$`, at most 128 bytes.
pub fn type_name(value: &str) -> Result<String> {
    let parts: Vec<&str> = value.split('.').collect();
    let segment = |s: &&str| {
        let b = s.as_bytes();
        !b.is_empty()
            && b[0].is_ascii_lowercase()
            && b.iter()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
    };
    if value.len() > MAX_TYPE_NAME || !(2..=4).contains(&parts.len()) || !parts.iter().all(segment)
    {
        return Err(invalid("type_name_invalid"));
    }
    Ok(value.to_owned())
}

/// `^[a-z][a-z0-9_]{0,31}$`.
pub fn channel(value: &str) -> Result<String> {
    if !token(value, 32) {
        return Err(invalid("channel_invalid"));
    }
    Ok(value.to_owned())
}

pub fn stage(value: &str) -> Result<String> {
    if !token(value, 64) {
        return Err(invalid("stage_invalid"));
    }
    Ok(value.to_owned())
}

/// Checks and canonicalizes a declaration: unique names, string bounds defaulted.
pub fn declaration(mut properties: Vec<PropertyDecl>) -> Result<Vec<PropertyDecl>> {
    if properties.len() > MAX_PROPERTIES {
        return Err(invalid("properties_invalid"));
    }
    for p in &mut properties {
        if !token(&p.name, 64) {
            return Err(invalid("properties_invalid"));
        }
        p.max_length = match (p.kind, p.max_length) {
            (PropertyType::String, None) => Some(MAX_STRING_PROPERTY),
            (PropertyType::String, Some(n)) if (1..=MAX_STRING_PROPERTY).contains(&n) => Some(n),
            (_, None) => None,
            _ => return Err(invalid("properties_invalid")),
        };
    }
    properties.sort_by(|a, b| a.name.cmp(&b.name));
    if properties.windows(2).any(|w| w[0].name == w[1].name) {
        return Err(invalid("properties_invalid"));
    }
    Ok(properties)
}

/// A replacement that removes a property or changes its type would make stored
/// activities disagree with their type; refused once the type is in use.
pub fn incompatible(old: &[PropertyDecl], new: &[PropertyDecl]) -> bool {
    old.iter().any(|o| {
        new.iter()
            .find(|n| n.name == o.name)
            .is_none_or(|n| n.kind != o.kind)
    })
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeWrite {
    #[serde(default)]
    pub store_id: Option<StoreId>,
    pub name: String,
    pub channel: String,
    pub direction: Direction,
    #[serde(default)]
    pub properties: Vec<PropertyDecl>,
    #[serde(default)]
    pub stage: Option<String>,
}
impl TypeWrite {
    pub fn normalize(mut self) -> Result<Self> {
        self.name = type_name(&self.name)?;
        if self.name == RESERVED_TYPE {
            return Err(invalid("type_reserved"));
        }
        self.channel = channel(&self.channel)?;
        self.properties = declaration(self.properties)?;
        self.stage = self.stage.as_deref().map(stage).transpose()?;
        Ok(self)
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeUpdate {
    pub revision: i64,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub direction: Option<Direction>,
    #[serde(default, deserialize_with = "nullable")]
    pub stage: Option<Option<String>>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub properties: Option<Vec<PropertyDecl>>,
}
impl TypeUpdate {
    pub fn normalize(mut self) -> Result<Self> {
        if self.revision < 1
            || (self.channel.is_none()
                && self.direction.is_none()
                && self.stage.is_none()
                && self.enabled.is_none()
                && self.properties.is_none())
        {
            return Err(invalid("update_invalid"));
        }
        self.channel = self.channel.as_deref().map(channel).transpose()?;
        if let Some(Some(s)) = &self.stage {
            self.stage = Some(Some(stage(s)?));
        }
        self.properties = self.properties.map(declaration).transpose()?;
        Ok(self)
    }
}

fn nullable<'de, T: Deserialize<'de>, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityWrite {
    #[serde(default)]
    pub store_id: Option<StoreId>,
    pub activity_key: String,
    pub profile_id: ProfileId,
    #[serde(rename = "type")]
    pub type_name: String,
    pub occurred_at: String,
    #[serde(default)]
    pub campaign_id: Option<Uuid>,
    #[serde(default)]
    pub ad_id: Option<Uuid>,
    #[serde(default)]
    pub properties: Map<String, Value>,
}

/// The request after parsing, before validation against the current type.
#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub activity_key: String,
    pub profile_id: ProfileId,
    pub type_name: String,
    pub occurred_at: DateTime<Utc>,
    pub campaign_id: Option<Uuid>,
    pub ad_id: Option<Uuid>,
    pub properties: Map<String, Value>,
}

pub fn activity_key(value: &str) -> Result<String> {
    let b = value.as_bytes();
    if b.is_empty() || b.len() > MAX_ACTIVITY_KEY || !b.iter().all(|c| (0x21..=0x7e).contains(c)) {
        return Err(invalid("activity_key_invalid"));
    }
    Ok(value.to_owned())
}

/// RFC 3339 with an explicit offset, normalized to UTC microseconds (PostgreSQL precision).
pub fn timestamp(value: &str) -> Option<DateTime<Utc>> {
    if value.len() > 40 {
        return None;
    }
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|t| t.with_timezone(&Utc).trunc_subsecs(6))
}

impl ActivityWrite {
    /// Shape only: no type declaration is consulted, so a retry can be matched
    /// against its stored fingerprint before the current type is read.
    pub fn parse(self) -> Result<Activity> {
        if self.ad_id.is_some() && self.campaign_id.is_none() {
            return Err(invalid("ad_invalid"));
        }
        Ok(Activity {
            activity_key: activity_key(&self.activity_key)?,
            profile_id: self.profile_id,
            type_name: type_name(&self.type_name).map_err(|_| invalid("type_unknown"))?,
            occurred_at: timestamp(&self.occurred_at).ok_or(invalid("occurred_at_invalid"))?,
            campaign_id: self.campaign_id,
            ad_id: self.ad_id,
            properties: self.properties,
        })
    }
}

/// Checks properties against a declaration and returns their stored form
/// (timestamps normalized). The encoded-size bound is measured by the database.
pub fn properties(
    declared: &[PropertyDecl],
    supplied: &Map<String, Value>,
) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    for (name, value) in supplied {
        let decl = declared
            .iter()
            .find(|d| &d.name == name)
            .ok_or(invalid("property_undeclared"))?;
        let stored = match (decl.kind, value) {
            (PropertyType::String, Value::String(s))
                if !s.contains('\0')
                    && s.len() <= usize::from(decl.max_length.unwrap_or(MAX_STRING_PROPERTY)) =>
            {
                value.clone()
            }
            (PropertyType::Number, Value::Number(n)) if n.as_f64().is_some_and(f64::is_finite) => {
                value.clone()
            }
            (PropertyType::Boolean, Value::Bool(_)) => value.clone(),
            (PropertyType::Timestamp, Value::String(s)) => match timestamp(s) {
                Some(t) => Value::String(t.to_rfc3339_opts(SecondsFormat::Micros, true)),
                None => return Err(invalid("property_invalid")),
            },
            _ => return Err(invalid("property_invalid")),
        };
        out.insert(name.clone(), stored);
    }
    if declared
        .iter()
        .any(|d| d.required && !supplied.contains_key(&d.name))
    {
        return Err(invalid("property_required"));
    }
    Ok(out)
}

/// SHA-256 of the canonical request. `serde_json::Map` is a sorted map in this
/// build (no `preserve_order`), so key order in the request cannot change it;
/// a unit test pins that. Timestamps are compared as normalized instants;
/// property values as submitted, so `1` and `1.0` differ.
pub fn fingerprint(store: StoreId, activity: &Activity) -> [u8; 32] {
    let canonical = json!({
        "store_id": store.0,
        "profile_id": activity.profile_id.0,
        "type": activity.type_name,
        "occurred_at": activity.occurred_at.to_rfc3339_opts(SecondsFormat::Micros, true),
        "campaign_id": activity.campaign_id,
        "ad_id": activity.ad_id,
        "properties": activity.properties,
    });
    Sha256::digest(canonical.to_string().as_bytes()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decl(name: &str, kind: PropertyType, required: bool) -> PropertyDecl {
        PropertyDecl {
            name: name.into(),
            kind,
            required,
            max_length: None,
        }
    }

    #[test]
    fn attribution_activity_types_names_channels_and_declarations() {
        for ok in [
            "email.sent",
            "call.completed",
            "a.b.c.d",
            "site_x.reviewed_2",
        ] {
            assert_eq!(type_name(ok).unwrap(), ok);
        }
        for bad in [
            "email",
            "Email.sent",
            "email..sent",
            "a.b.c.d.e",
            "1x.sent",
            "email.sent ",
            "e.s-x",
        ] {
            assert!(type_name(bad).is_err(), "{bad}");
        }
        assert!(type_name(&format!("a.{}", "b".repeat(127))).is_err());
        assert!(channel("email").is_ok() && channel(&"c".repeat(32)).is_ok());
        for bad in ["", "Email", "e-mail", &"c".repeat(33)] {
            assert!(channel(bad).is_err(), "{bad}");
        }
        let d = declaration(vec![
            decl("subject", PropertyType::String, true),
            decl("at", PropertyType::Timestamp, false),
        ])
        .unwrap();
        assert_eq!(d[0].name, "at");
        assert_eq!(d[1].max_length, Some(2000));
        for bad in [
            vec![
                decl("a", PropertyType::String, false),
                decl("a", PropertyType::Number, false),
            ],
            vec![decl("Bad", PropertyType::String, false)],
            vec![PropertyDecl {
                max_length: Some(10),
                ..decl("n", PropertyType::Number, false)
            }],
            vec![PropertyDecl {
                max_length: Some(2001),
                ..decl("s", PropertyType::String, false)
            }],
            (0..33)
                .map(|i| decl(&format!("p{i}"), PropertyType::Boolean, false))
                .collect(),
        ] {
            assert!(declaration(bad).is_err());
        }
        let reserved = TypeWrite {
            store_id: None,
            name: RESERVED_TYPE.into(),
            channel: "link".into(),
            direction: Direction::Inbound,
            properties: vec![],
            stage: None,
        };
        assert!(matches!(
            reserved.normalize(),
            Err(super::super::Error::Rejected {
                code: "type_reserved",
                ..
            })
        ));
    }

    #[test]
    fn attribution_activity_types_incompatible_changes_are_detected() {
        let old = vec![
            decl("a", PropertyType::String, false),
            decl("b", PropertyType::Number, true),
        ];
        let mut added = old.clone();
        added.push(decl("c", PropertyType::Boolean, true));
        assert!(!incompatible(&old, &added));
        let mut relaxed = old.clone();
        relaxed[1].required = false;
        relaxed[0].max_length = Some(10);
        assert!(!incompatible(&old, &relaxed));
        assert!(incompatible(&old, &old[..1]));
        let mut retyped = old.clone();
        retyped[1].kind = PropertyType::String;
        assert!(incompatible(&old, &retyped));
    }

    #[test]
    fn attribution_activities_properties_are_checked_against_the_declaration() {
        let declared = declaration(vec![
            decl("subject", PropertyType::String, true),
            PropertyDecl {
                max_length: Some(5),
                ..decl("short", PropertyType::String, false)
            },
            decl("score", PropertyType::Number, false),
            decl("ok", PropertyType::Boolean, false),
            decl("at", PropertyType::Timestamp, false),
        ])
        .unwrap();
        let map = |v: Value| v.as_object().unwrap().clone();
        let stored = properties(
            &declared,
            &map(json!({"subject":"Hi","score":2.5,"ok":true,"at":"2026-12-09T10:00:00.1234567+01:00"})),
        )
        .unwrap();
        assert_eq!(stored["at"], "2026-12-09T09:00:00.123456Z");
        let code = |v: Value| match properties(&declared, &map(v)) {
            Err(super::super::Error::Rejected { code, .. }) => code,
            other => panic!("{:?}", other.map(|_| ())),
        };
        assert_eq!(
            code(json!({"subject":"Hi","other":1})),
            "property_undeclared"
        );
        assert_eq!(code(json!({"score":1})), "property_required");
        assert_eq!(code(json!({"subject":1})), "property_invalid");
        assert_eq!(code(json!({"subject":"a\u{0}b"})), "property_invalid");
        assert_eq!(
            code(json!({"subject":"x","short":"toolong"})),
            "property_invalid"
        );
        assert_eq!(code(json!({"subject":"x","ok":"true"})), "property_invalid");
        assert_eq!(
            code(json!({"subject":"x","at":"2026-12-09 10:00"})),
            "property_invalid"
        );
        assert_eq!(
            code(json!({"subject":"x","at":"2026-12-09T10:00:00"})),
            "property_invalid"
        );
    }

    #[test]
    fn attribution_activities_keys_times_and_fingerprints_are_canonical() {
        assert!(activity_key("order-42/email:1").is_ok());
        for bad in ["", "has space", "é", &"k".repeat(129)] {
            assert!(activity_key(bad).is_err(), "{bad}");
        }
        assert!(timestamp("2026-12-09T10:00:00Z").is_some());
        assert!(timestamp("2026-12-09T10:00:00").is_none());
        let store = StoreId(Uuid::new_v4());
        let profile = ProfileId(Uuid::new_v4());
        let parse = |body: Value| {
            serde_json::from_value::<ActivityWrite>(body)
                .unwrap()
                .parse()
                .unwrap()
        };
        let a = parse(
            json!({"activity_key":"k","profile_id":profile,"type":"email.sent","occurred_at":"2026-12-09T10:00:00+01:00","properties":{"a":1,"b":"x"}}),
        );
        let b = parse(
            json!({"properties":{"b":"x","a":1},"type":"email.sent","activity_key":"k","occurred_at":"2026-12-09T09:00:00.000000Z","profile_id":profile}),
        );
        assert_eq!(fingerprint(store, &a), fingerprint(store, &b));
        let c = parse(
            json!({"activity_key":"k","profile_id":profile,"type":"email.sent","occurred_at":"2026-12-09T09:00:00Z","properties":{"a":2,"b":"x"}}),
        );
        assert_ne!(fingerprint(store, &a), fingerprint(store, &c));
        assert_ne!(
            fingerprint(StoreId(Uuid::new_v4()), &a),
            fingerprint(store, &a)
        );
        let orphan_ad = serde_json::from_value::<ActivityWrite>(json!({"activity_key":"k","profile_id":profile,"type":"email.sent","occurred_at":"2026-12-09T09:00:00Z","ad_id":Uuid::new_v4()})).unwrap();
        assert!(orphan_ad.parse().is_err());
    }
}
