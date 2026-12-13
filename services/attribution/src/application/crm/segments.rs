//! Saved segment rules (plan 05A). Pure: the rule grammar, its bounds and write
//! shapes. The PostgreSQL adapter compiles a validated rule to bound parameters.
use super::{
    Result,
    activities::{stage, type_name},
    invalid,
    profiles::{ProfileKind, tag, token},
};
use crate::application::setup::StoreId;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// A leaf at the root has depth 1.
pub const MAX_DEPTH: usize = 4;
pub const MAX_LEAVES: usize = 32;
pub const MAX_CHILDREN: usize = 32;
/// The encoded, normalized rule.
pub const MAX_RULE_BYTES: usize = 16384;
pub const MAX_STRING_BYTES: usize = 2000;
pub const MAX_IN_VALUES: usize = 32;
pub const MAX_MIN_COUNT: u32 = 1000;
pub const MAX_WITHIN_DAYS: u32 = 3650;
pub const MAX_NAME_CHARS: usize = 120;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Rule {
    All(Vec<Rule>),
    Any(Vec<Rule>),
    Not(Box<Rule>),
    Attribute(AttributeLeaf),
    Tag(String),
    Kind(ProfileKind),
    ContactStatus(ContactStatus),
    Activity(ActivityLeaf),
    Enrollment(EnrollmentLeaf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    In,
    Contains,
    Exists,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttributeLeaf {
    pub key: String,
    pub op: Op,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactStatus {
    Allowed,
    Suppressed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityLeaf {
    #[serde(rename = "type")]
    pub type_name: String,
    pub min_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub within_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub campaign_id: Option<Uuid>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentLeaf {
    pub campaign_id: Uuid,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ad_id: Option<Uuid>,
}

fn rule_invalid() -> super::Error {
    invalid("rule_invalid")
}

fn scalar(value: &Value) -> bool {
    match value {
        Value::String(s) => s.len() <= MAX_STRING_BYTES && !s.contains('\0'),
        Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
        Value::Bool(_) => true,
        _ => false,
    }
}

impl AttributeLeaf {
    fn check(&self) -> Result<()> {
        if !token(&self.key, 64) {
            return Err(rule_invalid());
        }
        let valid = match (self.op, &self.value) {
            (Op::Exists, None) => true,
            (Op::Eq | Op::Neq, Some(v)) => scalar(v),
            (Op::Lt | Op::Lte | Op::Gt | Op::Gte, Some(v)) => v.is_number() && scalar(v),
            (Op::In, Some(Value::Array(items))) => {
                (1..=MAX_IN_VALUES).contains(&items.len()) && items.iter().all(scalar)
            }
            (Op::Contains, Some(Value::String(s))) => {
                !s.is_empty() && scalar(&Value::from(s.as_str()))
            }
            _ => false,
        };
        if valid { Ok(()) } else { Err(rule_invalid()) }
    }
}

impl Rule {
    /// Shape and bounds; references are checked by the adapter in the segment's store.
    pub fn validate(&self) -> Result<()> {
        let mut leaves = 0;
        self.walk(1, &mut leaves)?;
        let bytes = serde_json::to_vec(self).map_err(|_| rule_invalid())?;
        if bytes.len() > MAX_RULE_BYTES {
            return Err(rule_invalid());
        }
        Ok(())
    }

    fn walk(&self, depth: usize, leaves: &mut usize) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(rule_invalid());
        }
        match self {
            Rule::All(children) | Rule::Any(children) => {
                if !(1..=MAX_CHILDREN).contains(&children.len()) {
                    return Err(rule_invalid());
                }
                for child in children {
                    child.walk(depth + 1, leaves)?;
                }
                return Ok(());
            }
            Rule::Not(child) => return child.walk(depth + 1, leaves),
            Rule::Attribute(leaf) => leaf.check()?,
            Rule::Tag(value) => {
                tag(value).map_err(|_| rule_invalid())?;
            }
            Rule::Kind(_) | Rule::ContactStatus(_) => {}
            Rule::Activity(leaf) => {
                type_name(&leaf.type_name).map_err(|_| rule_invalid())?;
                if !(1..=MAX_MIN_COUNT).contains(&leaf.min_count)
                    || leaf
                        .within_days
                        .is_some_and(|d| !(1..=MAX_WITHIN_DAYS).contains(&d))
                {
                    return Err(rule_invalid());
                }
            }
            Rule::Enrollment(leaf) => {
                if let Some(s) = &leaf.stage {
                    stage(s).map_err(|_| rule_invalid())?;
                }
            }
        }
        *leaves += 1;
        if *leaves > MAX_LEAVES {
            return Err(rule_invalid());
        }
        Ok(())
    }

    /// Every leaf, depth first, for the adapter's reference checks.
    pub fn leaves(&self) -> Vec<&Rule> {
        match self {
            Rule::All(children) | Rule::Any(children) => {
                children.iter().flat_map(Rule::leaves).collect()
            }
            Rule::Not(child) => child.leaves(),
            leaf => vec![leaf],
        }
    }
}

pub fn name(value: &str) -> Result<String> {
    let count = value.chars().count();
    if count == 0
        || count > MAX_NAME_CHARS
        || value.trim() != value
        || value.chars().any(char::is_control)
    {
        return Err(invalid("name_invalid"));
    }
    Ok(value.to_owned())
}

/// `POST /v1/segments`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentWrite {
    #[serde(default)]
    pub store_id: Option<StoreId>,
    pub name: String,
    pub rule: Rule,
}
impl SegmentWrite {
    pub fn normalize(mut self) -> Result<Self> {
        self.name = name(&self.name)?;
        self.rule.validate()?;
        Ok(self)
    }
}

/// `PATCH /v1/segments/{id}`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentUpdate {
    pub revision: i64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub rule: Option<Rule>,
}
impl SegmentUpdate {
    pub fn normalize(mut self) -> Result<Self> {
        if let Some(n) = &self.name {
            self.name = Some(name(n)?);
        }
        if let Some(rule) = &self.rule {
            rule.validate()?;
        }
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::crm::Error;
    use serde_json::json;

    fn parse(value: Value) -> Result<Rule> {
        let rule: Rule = serde_json::from_value(value).map_err(|_| rule_invalid())?;
        rule.validate()?;
        Ok(rule)
    }
    fn refused(value: Value) {
        match parse(value.clone()) {
            Err(Error::Rejected { code, .. }) => assert_eq!(code, "rule_invalid", "{value}"),
            other => panic!("{value}: {other:?}"),
        }
    }
    fn tag_leaf() -> Value {
        json!({"tag": "vip"})
    }

    #[test]
    fn attribution_segments_rules_parse_every_node_and_leaf() {
        let rule = json!({"all": [
            {"any": [{"tag": "vip"}, {"kind": "person"}, {"contact_status": "allowed"}]},
            {"not": {"attribute": {"key": "plan", "op": "eq", "value": "pro"}}},
            {"attribute": {"key": "score", "op": "gte", "value": 2.5}},
            {"attribute": {"key": "city", "op": "in", "value": ["Ljubljana", 3, true]}},
            {"attribute": {"key": "bio", "op": "contains", "value": "chef"}},
            {"attribute": {"key": "phone", "op": "exists"}},
            {"activity": {"type": "email.replied", "min_count": 2, "within_days": 30,
                          "campaign_id": Uuid::nil()}},
            {"enrollment": {"campaign_id": Uuid::nil(), "stage": "stopped", "ad_id": Uuid::nil()}}
        ]});
        let parsed = parse(rule.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&parsed).unwrap(),
            rule,
            "round trip is exact"
        );
        assert_eq!(parsed.leaves().len(), 10);
    }

    #[test]
    fn attribution_segments_rules_refuse_bad_shapes_and_bounds() {
        // Depth: a leaf at depth 4 is allowed, at depth 5 refused.
        parse(json!({"not": {"not": {"not": tag_leaf()}}})).unwrap();
        refused(json!({"not": {"not": {"not": {"not": tag_leaf()}}}}));
        // Leaves: 32 allowed, 33 refused.
        parse(json!({"any": vec![tag_leaf(); 32]})).unwrap();
        refused(json!({"all": [{"any": vec![tag_leaf(); 32]}, tag_leaf()]}));
        // Children: empty and 33 refused.
        refused(json!({"all": []}));
        refused(json!({"any": vec![tag_leaf(); 33]}));
        // Size: 16 KiB encoded.
        let long = "x".repeat(MAX_STRING_BYTES);
        refused(
            json!({"any": vec![json!({"attribute": {"key": "k", "op": "eq", "value": long}}); 9]}),
        );
        // Unknown and doubled keys, unknown nodes.
        refused(json!({"tag": "vip", "kind": "person"}));
        refused(json!({"xor": [tag_leaf()]}));
        refused(json!({"attribute": {"key": "k", "op": "eq", "value": 1, "extra": 1}}));
        // Operand types per operator.
        for bad in [
            json!({"key": "k", "op": "eq"}),
            json!({"key": "k", "op": "eq", "value": null}),
            json!({"key": "k", "op": "eq", "value": [1]}),
            json!({"key": "k", "op": "eq", "value": {"a": 1}}),
            json!({"key": "k", "op": "lt", "value": "1"}),
            json!({"key": "k", "op": "in", "value": []}),
            json!({"key": "k", "op": "in", "value": "a"}),
            json!({"key": "k", "op": "in", "value": [[1]]}),
            json!({"key": "k", "op": "in", "value": vec![1; 33]}),
            json!({"key": "k", "op": "contains", "value": ""}),
            json!({"key": "k", "op": "contains", "value": 1}),
            json!({"key": "k", "op": "exists", "value": 1}),
            json!({"key": "k", "op": "eq", "value": "a\u{0}"}),
            json!({"key": "k", "op": "eq", "value": "x".repeat(MAX_STRING_BYTES + 1)}),
            json!({"key": "Bad-Key", "op": "exists"}),
            json!({"key": "k'; DROP", "op": "exists"}),
            json!({"key": "k", "op": "like", "value": "a"}),
        ] {
            refused(json!({"attribute": bad}));
        }
        refused(json!({"tag": "Not A Tag"}));
        refused(json!({"kind": "robot"}));
        refused(json!({"contact_status": "maybe"}));
        refused(json!({"activity": {"type": "nodot", "min_count": 1}}));
        refused(json!({"activity": {"type": "a.b", "min_count": 0}}));
        refused(json!({"activity": {"type": "a.b", "min_count": 1001}}));
        refused(json!({"activity": {"type": "a.b", "min_count": 1, "within_days": 0}}));
        refused(json!({"activity": {"type": "a.b", "min_count": 1, "within_days": 3651}}));
        refused(json!({"enrollment": {"campaign_id": Uuid::nil(), "stage": "Bad Stage"}}));
        refused(json!({"enrollment": {"stage": "s1"}}));
        parse(json!({"activity": {"type": "a.b", "min_count": 1000, "within_days": 3650}}))
            .unwrap();
    }

    #[test]
    fn attribution_segments_names_are_bounded() {
        assert_eq!(name("VIP buyers").unwrap(), "VIP buyers");
        assert!(name(&"é".repeat(120)).is_ok());
        for bad in ["", " lead", "lead ", "a\nb", &"x".repeat(121)] {
            assert!(name(bad).is_err(), "{bad:?}");
        }
    }
}
