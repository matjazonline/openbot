//! Blueprint format version 1: one unit and what is configured under it (plan 10, 01A; gate
//! 10B-P01-D1 r3).
//!
//! Every field except a unit's, agent's, skill's or room's `slug` is optional: an unstated field
//! means "leave it as it is" (plan 10, 02B). A stated set-valued list replaces the live list.
//! Explicit `null` is refused everywhere, so absence is the only way to say "leave it"; a value
//! is cleared with a value instead: `""` for optional text, `escalation: inherit`,
//! `target_date: none`, an agent's `model: default`, a role holder `""`.
//!
//! The types hold no credential, connection definition or provenance; what a unit holds that the
//! format does not carry is listed in [`Blueprint::omitted`], which plan and apply ignore.
use std::fmt;

use chrono::NaiveDate;
use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::{Deserialize, Serialize, Serializer};

use crate::domain::local_agents::LocalPermissions;
use crate::domain::workflow::TypeName;
use crate::entities::agent_capability::{AgentBuiltinTool, AgentToolAlias};
use crate::entities::department::DepartmentKind;
use crate::entities::value_objects::{
    ChannelSlug, DepartmentSlug, EmailAddress, HttpConnectionSlug, McpConnectionSlug, ModelName,
    ModelProvider, PrincipalSlug, SkillSlug,
};
use crate::entities::workflow_escalation::EscalationPolicy;

/// The only format version this build reads and writes.
pub const FORMAT_VERSION: u32 = 1;

/// Deserialize a stated field: an explicit `null` is refused as the inner type's "invalid type".
fn present<'de, D, T>(decoder: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(decoder).map(Some)
}

/// `format_version`, which must be [`FORMAT_VERSION`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormatVersion;

impl Serialize for FormatVersion {
    fn serialize<S: Serializer>(&self, encoder: S) -> Result<S::Ok, S::Error> {
        encoder.serialize_u32(FORMAT_VERSION)
    }
}

impl<'de> Deserialize<'de> for FormatVersion {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        let version = u64::deserialize(decoder)?;
        if version != u64::from(FORMAT_VERSION) {
            return Err(de::Error::custom(format!(
                "format_version {version} is not supported; this build reads version {FORMAT_VERSION}"
            )));
        }
        Ok(Self)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blueprint {
    pub format_version: FormatVersion,
    pub unit: UnitSpec,
    /// What the exported subtree holds that the format does not carry. Informational: excluded
    /// from the digest and ignored by plan and apply.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub omitted: Vec<Omission>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitSpec {
    pub slug: DepartmentSlug,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub kind: Option<DepartmentKind>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub target_date: Option<TargetDate>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub charter: Option<String>,
    /// `true` archives the unit (Plan08); the only removal a document can state.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub archived: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub escalation: Option<EscalationSpec>,
    /// A set keyed by period.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub budgets: Option<Vec<BudgetSpec>>,
    /// The units whose agents may ask this one (plan 11 D1.8): a set keyed by `from`.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub requests: Option<Vec<RequestSpec>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub roles: Option<RolesSpec>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub members: Option<Vec<PrincipalSlug>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<SkillSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<AgentSpec>,
    /// The unit's own desk, the one its provisioning record names (not a slug match). Its `slug`
    /// is optional: a unit the document creates gets its desk at the unit's slug.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub desk: Option<DeskSpec>,
    /// The unit's other desks; each states its `slug`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub desks: Vec<DeskSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rooms: Vec<RoomSpec>,
    /// Procedures the unit manages, carried as source (04C).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub procedures: Vec<ProcedureSpec>,
    /// Compiled OpenAPI/GraphQL HTTP connection operations (never credentials).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub http_operations: Vec<HttpConnectionOperationSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub units: Vec<UnitSpec>,
}

/// Portable definition of a generated OpenAPI/GraphQL HTTP operation bound to a connection slot
/// slug and pinned origin (never carries secrets or vault grants).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpConnectionOperationSpec {
    pub connection: HttpConnectionSlug,
    pub origin: String,
    pub operation_slug: TypeName,
    pub display_name: String,
    #[serde(default)]
    pub description: String,
    pub method: String,
    pub path_template: String,
    pub protocol: serde_json::Value,
    pub input_schema: serde_json::Value,
    pub output_schema: serde_json::Value,
    pub read_only: bool,
    pub requires_approval: bool,
}

impl HttpConnectionOperationSpec {
    pub fn from_generated(
        connection: HttpConnectionSlug,
        origin: String,
        op: &crate::application::integrations::spec_import::GeneratedConnectionOperation,
    ) -> crate::app_error::AppResult<Self> {
        let operation_slug = TypeName::parse(op.operation_slug.as_str()).map_err(|_| {
            crate::app_error::AppError::BadRequest("Invalid generated operation slug".into())
        })?;
        let protocol = serde_json::to_value(&op.protocol).map_err(|_| {
            crate::app_error::AppError::BadRequest("Invalid generated operation protocol".into())
        })?;
        Ok(Self {
            connection,
            origin,
            operation_slug,
            display_name: op.display_name.clone(),
            description: op.description.clone(),
            method: op.method.as_str().to_owned(),
            path_template: op.path_template.clone(),
            protocol,
            input_schema: op.input_schema.clone(),
            output_schema: op.output_schema.clone(),
            read_only: op.read_only,
            requires_approval: op.requires_approval,
        })
    }

    pub fn to_generated(
        &self,
    ) -> crate::app_error::AppResult<
        crate::application::integrations::spec_import::GeneratedConnectionOperation,
    > {
        use crate::application::integrations::{
            destinations::HttpMethodPolicy,
            spec_import::{GeneratedConnectionOperation, GeneratedOperationProtocol},
        };
        let method = HttpMethodPolicy::parse(&self.method).map_err(|_| {
            crate::app_error::AppError::BadRequest(
                "Invalid HTTP method in blueprint operation".into(),
            )
        })?;
        let protocol: GeneratedOperationProtocol = serde_json::from_value(self.protocol.clone())
            .map_err(|_| {
                crate::app_error::AppError::BadRequest(
                    "Invalid protocol payload in blueprint HTTP operation".into(),
                )
            })?;
        let op = GeneratedConnectionOperation {
            operation_slug: self.operation_slug.as_str().to_owned(),
            display_name: self.display_name.clone(),
            description: self.description.clone(),
            method,
            path_template: self.path_template.clone(),
            protocol,
            input_schema: self.input_schema.clone(),
            output_schema: self.output_schema.clone(),
            read_only: self.read_only,
            requires_approval: self.requires_approval,
        };
        op.validate()?;
        Ok(op)
    }
}

impl UnitSpec {
    pub fn new(slug: DepartmentSlug) -> Self {
        Self {
            slug,
            name: None,
            description: None,
            kind: None,
            target_date: None,
            charter: None,
            archived: None,
            escalation: None,
            budgets: None,
            requests: None,
            roles: None,
            members: None,
            skills: Vec::new(),
            agents: Vec::new(),
            desk: None,
            desks: Vec::new(),
            rooms: Vec::new(),
            procedures: Vec::new(),
            http_operations: Vec::new(),
            units: Vec::new(),
        }
    }
}

/// Defines a value that is either one keyword or a value of another shape, so clearing is stated
/// with a word rather than `null`.
macro_rules! keyword_or {
    ($name:ident, $keyword:literal, $word:ident, $value:ident($inner:ty), $expecting:literal) => {
        #[derive(Debug, Clone, PartialEq)]
        pub enum $name {
            $word,
            $value($inner),
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, encoder: S) -> Result<S::Ok, S::Error> {
                match self {
                    Self::$word => encoder.serialize_str($keyword),
                    Self::$value(value) => value.serialize(encoder),
                }
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
                struct Choice;
                impl<'de> Visitor<'de> for Choice {
                    type Value = $name;
                    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                        f.write_str($expecting)
                    }
                    fn visit_str<E: de::Error>(self, value: &str) -> Result<$name, E> {
                        if value == $keyword {
                            Ok($name::$word)
                        } else {
                            Err(E::invalid_value(de::Unexpected::Str(value), &self))
                        }
                    }
                    fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<$name, M::Error> {
                        <$inner>::deserialize(de::value::MapAccessDeserializer::new(map))
                            .map($name::$value)
                    }
                }
                decoder.deserialize_any(Choice)
            }
        }
    };
}

keyword_or!(
    EscalationSpec,
    "inherit",
    Inherit,
    Policy(EscalationPolicy),
    "`inherit` or an escalation policy {notify, hops}"
);

keyword_or!(
    AgentModel,
    "default",
    Default,
    Pinned(PinnedModel),
    "`default` or a model {provider, model}"
);

/// A goal's target date, or `none` to state that it has none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetDate {
    None,
    Date(NaiveDate),
}

impl Serialize for TargetDate {
    fn serialize<S: Serializer>(&self, encoder: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::None => encoder.serialize_str("none"),
            Self::Date(date) => encoder.serialize_str(&date.format("%Y-%m-%d").to_string()),
        }
    }
}

impl<'de> Deserialize<'de> for TargetDate {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        let value = String::deserialize(decoder)?;
        if value == "none" {
            return Ok(Self::None);
        }
        NaiveDate::parse_from_str(&value, "%Y-%m-%d")
            .map(Self::Date)
            .map_err(|_| de::Error::custom("expected `none` or a date YYYY-MM-DD"))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedModel {
    pub provider: ModelProvider,
    pub model: ModelName,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BudgetPeriod {
    Day,
    Month,
    Total,
}

impl BudgetPeriod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Month => "month",
            Self::Total => "total",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "day" => Some(Self::Day),
            "month" => Some(Self::Month),
            "total" => Some(Self::Total),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetSpec {
    pub period: BudgetPeriod,
    pub cap_micros: u64,
}

/// A request rule (plan 11 D1.8): agents of the unit `from`, or of any unit below it, may ask
/// this unit, reading up to `max_level`. `from` is a unit of the target company or one the same
/// document creates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestSpec {
    pub from: DepartmentSlug,
    pub max_level: crate::entities::access_level::AccessLevel,
}

/// A single role holder, or `""` to state that there is none.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Holder(pub Option<PrincipalSlug>);

impl Serialize for Holder {
    fn serialize<S: Serializer>(&self, encoder: S) -> Result<S::Ok, S::Error> {
        encoder.serialize_str(self.0.as_ref().map_or("", |slug| slug.as_str()))
    }
}

impl<'de> Deserialize<'de> for Holder {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        let value = String::deserialize(decoder)?;
        let value = value.trim();
        Ok(Self(
            (!value.is_empty()).then(|| PrincipalSlug::from(value)),
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RolesSpec {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub lead: Option<Holder>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub reviewers: Option<Vec<PrincipalSlug>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub sponsors: Option<SponsorsSpec>,
}

/// A goal's sponsors: the one who decides, and the informed ones (sponsor rows that do not
/// decide).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SponsorsSpec {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub decider: Option<Holder>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub informed: Option<Vec<PrincipalSlug>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSpec {
    pub slug: PrincipalSlug,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<String>,
    /// The agent's system prompt.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub prompt: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub model: Option<AgentModel>,
    /// Ordered: the order is the agent's tool order.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub tools: Option<Vec<ToolGrant>>,
    /// Ordered skill slugs: the order is the agent's skill order.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub skills: Option<Vec<SkillSlug>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub open_to_public: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub native_permissions: Option<LocalPermissions>,
}

/// A built-in tool by the name the agent sees (`message.send`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinName(pub AgentBuiltinTool);

impl Serialize for BuiltinName {
    fn serialize<S: Serializer>(&self, encoder: S) -> Result<S::Ok, S::Error> {
        encoder.serialize_str(self.0.name())
    }
}

impl<'de> Deserialize<'de> for BuiltinName {
    fn deserialize<D: Deserializer<'de>>(decoder: D) -> Result<Self, D::Error> {
        let value = String::deserialize(decoder)?;
        AgentBuiltinTool::parse(&value)
            .map(Self)
            .ok_or_else(|| de::Error::custom(format!("unknown built-in tool `{value}`")))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpGrant {
    pub connection: McpConnectionSlug,
    pub operation: TypeName,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpGrant {
    pub connection: HttpConnectionSlug,
    pub operation: TypeName,
}

/// What one tool grant binds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantSource {
    Builtin(BuiltinName),
    /// The connection's currently reviewed version of the operation, as the editor binds it.
    Mcp(McpGrant),
    /// A registered HTTP operation on a company HTTP connection, named by connection slug.
    Http(HttpGrant),
    /// The agent's live binding with this alias, unchanged, at this position. It is how a
    /// document keeps a binding v1 cannot express (workflow tools); plan refuses one the target
    /// agent does not have.
    Existing(AgentToolAlias),
}

/// One tool grant: `{builtin: <tool>}`, `{mcp: {connection, operation}}`,
/// `{http: {connection, operation}}` or `{existing: <alias>}`, the first three with an optional
/// `alias`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawGrant", into = "RawGrant")]
pub struct ToolGrant {
    pub source: GrantSource,
    pub alias: Option<AgentToolAlias>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawGrant {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    builtin: Option<BuiltinName>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    mcp: Option<McpGrant>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    http: Option<HttpGrant>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    existing: Option<AgentToolAlias>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    alias: Option<AgentToolAlias>,
}

impl TryFrom<RawGrant> for ToolGrant {
    type Error = String;
    fn try_from(raw: RawGrant) -> Result<Self, String> {
        let source = match (raw.builtin, raw.mcp, raw.http, raw.existing) {
            (Some(tool), None, None, None) => GrantSource::Builtin(tool),
            (None, Some(mcp), None, None) => GrantSource::Mcp(mcp),
            (None, None, Some(http), None) => GrantSource::Http(http),
            (None, None, None, Some(alias)) => {
                if raw.alias.is_some() {
                    return Err(
                        "an `existing` grant is named by its alias; state no `alias`".into(),
                    );
                }
                GrantSource::Existing(alias)
            }
            _ => {
                return Err(
                    "a tool grant states exactly one of `builtin`, `mcp`, `http` or `existing`"
                        .into(),
                );
            }
        };
        Ok(Self {
            source,
            alias: raw.alias,
        })
    }
}

impl From<ToolGrant> for RawGrant {
    fn from(grant: ToolGrant) -> Self {
        let mut raw = RawGrant {
            builtin: None,
            mcp: None,
            http: None,
            existing: None,
            alias: grant.alias,
        };
        match grant.source {
            GrantSource::Builtin(tool) => raw.builtin = Some(tool),
            GrantSource::Mcp(mcp) => raw.mcp = Some(mcp),
            GrantSource::Http(http) => raw.http = Some(http),
            GrantSource::Existing(alias) => raw.existing = Some(alias),
        }
        raw
    }
}

impl ToolGrant {
    /// The alias the grant is known by when it states one, or the one its kind implies.
    pub fn stated_alias(&self) -> Option<&str> {
        match (&self.alias, &self.source) {
            (Some(alias), _) => Some(alias.as_str()),
            (None, GrantSource::Existing(alias)) => Some(alias.as_str()),
            (None, GrantSource::Builtin(tool)) => Some(tool.0.name()),
            (None, GrantSource::Mcp(_) | GrantSource::Http(_)) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillSpec {
    pub slug: SkillSlug,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<String>,
    /// SKILL.md's body, kept byte for byte (never trimmed).
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub instructions: Option<String>,
    /// A set of workflow tool names an agent must grant for this skill.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub required_tools: Option<Vec<TypeName>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeskAccess {
    /// Company members and the allowlist.
    Members,
    /// Anyone may write in.
    Public,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeskSpec {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub slug: Option<ChannelSlug>,
    /// A set of extra addresses the desk answers on.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub aliases: Option<Vec<ChannelSlug>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub access: Option<DeskAccess>,
    /// A set of outside email addresses allowed to write in.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub allowlist: Option<Vec<EmailAddress>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub enabled: Option<bool>,
    /// Whether a trusted sender may pull CC'd outsiders onto the desk's threads.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub third_parties: Option<bool>,
    /// The workflows bound to the desk (04A). Each entry configures the binding it names; a live
    /// binding the list does not name is left as it is (gate 10B-P04-D1 r2.7).
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub bindings: Option<Vec<BindingSpec>>,
}

impl DeskSpec {
    pub fn new(slug: Option<ChannelSlug>) -> Self {
        Self {
            slug,
            aliases: None,
            name: None,
            description: None,
            access: None,
            allowlist: None,
            enabled: None,
            third_parties: None,
            bindings: None,
        }
    }
}

mod bindings;
pub use bindings::*;

/// A room (plan 09): members-only, no third parties, access by its roster alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomSpec {
    pub slug: ChannelSlug,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub aliases: Option<Vec<ChannelSlug>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub name: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub enabled: Option<bool>,
    /// A set of the people and agents in the room.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub roster: Option<Vec<PrincipalSlug>>,
}

/// One thing the exported subtree holds that the document does not carry.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Omission {
    /// An archived descendant, with everything under it.
    ArchivedUnit {
        unit: DepartmentSlug,
    },
    /// An MCP connection the unit owns; it must exist, by this slug, where the document is
    /// applied.
    McpConnection {
        unit: DepartmentSlug,
        connection: McpConnectionSlug,
    },
    /// An HTTP connection the unit owns, named by its slug and origin; it must exist, by this
    /// slug, where the document is applied.
    HttpConnection {
        unit: DepartmentSlug,
        slug: HttpConnectionSlug,
        origin: String,
    },
    /// A model connection the unit owns. `default` says the unit's default model comes from it,
    /// which a document cannot state (it is a setting of the credential-bearing connection).
    ModelConnection {
        unit: DepartmentSlug,
        provider: ModelProvider,
        default: bool,
    },
    KnowledgeDocuments {
        unit: DepartmentSlug,
        count: u64,
    },
    SkillFiles {
        skill: SkillSlug,
        count: u64,
    },
    /// An agent's workflow tool bindings, written as `existing` grants (plan 10, 04 owns them).
    WorkflowTool {
        agent: PrincipalSlug,
        aliases: Vec<AgentToolAlias>,
    },
    /// Members of the unit who have no address in the company, so a document cannot name them.
    UnaddressedMember {
        unit: DepartmentSlug,
        count: u64,
    },
    /// Two bindings of one key on the desk (plan 10 p04 D1.2): none of its bindings is written.
    AmbiguousBindings {
        desk: ChannelSlug,
    },
    /// A binding the format cannot state (D1.6).
    Binding {
        desk: ChannelSlug,
        binding: uuid::Uuid,
        reason: BindingOmission,
    },
    /// A written binding's opaque resources (non-HTTP/MCP or missing/deleted connections) that a
    /// document cannot express by slug.
    BindingResources {
        desk: ChannelSlug,
        binding: uuid::Uuid,
    },
    /// A written binding's escalation, which is not the default (r2.2).
    BindingEscalation {
        desk: ChannelSlug,
        binding: uuid::Uuid,
    },
    /// A written binding's run-as, who has no address in the company.
    BindingRunAs {
        desk: ChannelSlug,
        binding: uuid::Uuid,
    },
    /// A procedure the unit manages with a draft newer than its publication, or none (04C.5).
    ProcedureDraft {
        unit: DepartmentSlug,
        procedure: uuid::Uuid,
    },
    /// A procedure the unit manages, left out because the units' procedures do not fit the
    /// document's bounds (more than `MAX_PROCEDURES`, or past the byte bound with them): its
    /// bindings still name it, which applies where it was exported (B2-F4). The read stops one
    /// past the bound, so past it at most `MAX_PROCEDURES + 1` are listed.
    ProcedureLeftOut {
        unit: DepartmentSlug,
        procedure: uuid::Uuid,
    },
    /// A published procedure's captured HTTP or MCP operation whose connection was deleted or
    /// soft-deleted; the procedure is omitted from `unit.procedures` while its bindings still name
    /// it by id.
    ProcedureOperation {
        procedure: uuid::Uuid,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        slot: Option<crate::domain::workflow::ResourceName>,
        operation: TypeName,
    },
    /// Schedules of a binding that is not written (D1.6), or that the format cannot nest.
    Schedules {
        desk: ChannelSlug,
        binding: uuid::Uuid,
        count: u64,
    },
    /// Two live schedules of one name on a written binding (r2.5): none of its schedules is
    /// written.
    AmbiguousSchedules {
        desk: ChannelSlug,
        binding: uuid::Uuid,
    },
    /// A one-off that has already run (r2.5).
    SpentSchedule {
        desk: ChannelSlug,
        binding: uuid::Uuid,
        name: String,
    },
    /// Schedules on the desk that run a company-wide binding (r2.5).
    CompanyWideSchedule {
        desk: ChannelSlug,
        count: u64,
    },
}

/// Why a binding is not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindingOmission {
    /// A responder edited in the product, or composed with custom steps: its source is no longer
    /// the reply template's (B1 refinement 1).
    EditedResponder,
    /// A responder whose agent has no address in the company.
    UnaddressedAgent,
    /// A procedure binding pinned to a version older than its definition's latest.
    SupersededVersion,
}
