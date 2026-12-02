//! A desk's bindings, their schedules, and carried procedures (plan 10 p04, 04A–04C; gate
//! `10B-P04-D1` D1.1). Split from the document types when the module crossed its length bound.
use serde::{Deserialize, Serialize};

use super::present;
use crate::entities::value_objects::PrincipalSlug;

/// One workflow bound to a desk: exactly one of `responder`, `template` and `procedure`, and the
/// binding's own settings (04A, gate 10B-P04-D1 D1.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BindingSpec {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub responder: Option<ResponderSpec>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub template: Option<TemplateBindingSpec>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub procedure: Option<ProcedureBindingSpec>,
    /// Unstated on a new binding, it is active.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub active: Option<bool>,
    /// The person the binding's runs act as. Unstated on a new binding, the applying person.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub run_as: Option<PrincipalSlug>,
    /// A set keyed by name (04B). A stated list configures the schedules it names and leaves the
    /// others as they are; none is ever deleted (D1.1).
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub schedules: Option<Vec<ScheduleSpec>>,
}

impl BindingSpec {
    /// The form this entry states; parse has refused any other number of forms.
    pub fn form(&self) -> BindingForm<'_> {
        match (&self.responder, &self.template, &self.procedure) {
            (Some(responder), _, _) => BindingForm::Responder(responder),
            (_, Some(template), _) => BindingForm::Template(template),
            (_, _, Some(procedure)) => BindingForm::Procedure(procedure),
            (None, None, None) => unreachable!("parse refuses a binding without a form"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum BindingForm<'a> {
    Responder(&'a ResponderSpec),
    Template(&'a TemplateBindingSpec),
    Procedure(&'a ProcedureBindingSpec),
}

/// An agent answering the desk, as `create_desk_for_agent` provisions it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResponderSpec {
    pub agent: PrincipalSlug,
    pub reply: ReplySpec,
    /// Custom steps of the builder's step types (`BUILDER_STEP_TYPES`), at most
    /// `MAX_CUSTOM_STEPS`. Unstated means none.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub steps: Option<Vec<crate::application::workflow::templates::CustomStep>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplySpec {
    Autonomous,
    Reviewed,
}

/// A shipped template, by its catalogue id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateBindingSpec {
    pub name: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub parameters: Option<serde_json::Map<String, serde_json::Value>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub trigger: Option<TriggerSpec>,
}

/// A procedure of the company, by definition id, bound at its current published version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcedureBindingSpec {
    pub id: uuid::Uuid,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub parameters: Option<serde_json::Map<String, serde_json::Value>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub trigger: Option<TriggerSpec>,
}

/// Which messages start the binding's runs (`MessageTrigger`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerSpec {
    Direct,
    Any,
    Mentioned,
    MentionedOrReply,
}

impl From<TriggerSpec> for crate::domain::workflow::MessageTrigger {
    fn from(trigger: TriggerSpec) -> Self {
        match trigger {
            TriggerSpec::Direct => Self::Direct,
            TriggerSpec::Any => Self::Any,
            TriggerSpec::Mentioned => Self::Mentioned,
            TriggerSpec::MentionedOrReply => Self::MentionedOrReply,
        }
    }
}

impl From<crate::domain::workflow::MessageTrigger> for TriggerSpec {
    fn from(trigger: crate::domain::workflow::MessageTrigger) -> Self {
        use crate::domain::workflow::MessageTrigger;
        match trigger {
            MessageTrigger::Direct => Self::Direct,
            MessageTrigger::Any => Self::Any,
            MessageTrigger::Mentioned => Self::Mentioned,
            MessageTrigger::MentionedOrReply => Self::MentionedOrReply,
        }
    }
}

/// A schedule of a desk binding (04B, gate D1.1, r2.5): exactly one of `every` (seconds, at least
/// 60) and `at` (a one-off, the instant it runs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleSpec {
    pub name: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub every: Option<u64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub at: Option<chrono::DateTime<chrono::Utc>>,
    pub timezone: crate::domain::entities::schedule::ScheduleTimezone,
    /// Unstated on a new schedule, it is enabled.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub enabled: Option<bool>,
}

/// A schedule's cadence as a document states it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Cadence {
    Every(u64),
    At(chrono::DateTime<chrono::Utc>),
}

impl ScheduleSpec {
    /// The stated cadence; parse has refused any other combination.
    pub fn cadence(&self) -> Cadence {
        match (self.every, self.at) {
            (Some(seconds), _) => Cadence::Every(seconds),
            (None, Some(at)) => Cadence::At(at),
            (None, None) => unreachable!("parse refuses a schedule without a cadence"),
        }
    }
}

/// A company procedure carried as workflow YAML v1 source (04C): the unit that states it is its
/// managing department.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcedureSpec {
    pub id: uuid::Uuid,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub source: String,
}
