//! Human-operational work projected from workflow decisions, runs, binding refusals and delivery
//! failures (p08 D4.2).
//!
//! None of the states in this module is persisted as another workflow. Resolving an item always
//! means changing its source; reading this projection is side-effect free.

use std::{fmt, str::FromStr};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::entities::{address::AddressTarget, correlation::CorrelationId, transport::PrincipalId};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BusinessPriority {
    #[default]
    Normal,
    High,
    Urgent,
}

impl BusinessPriority {
    pub const ALL: [Self; 3] = [Self::Normal, Self::High, Self::Urgent];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::High => "high",
            Self::Urgent => "urgent",
        }
    }

    pub const fn sort_rank(self) -> u8 {
        match self {
            Self::Urgent => 0,
            Self::High => 1,
            Self::Normal => 2,
        }
    }
}

impl FromStr for BusinessPriority {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim().to_ascii_lowercase().as_str() {
            "normal" => Ok(Self::Normal),
            "high" => Ok(Self::High),
            "urgent" => Ok(Self::Urgent),
            _ => Err(format!("invalid business priority '{value}'")),
        }
    }
}

impl fmt::Display for BusinessPriority {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionSourceKind {
    /// One open workflow decision, for its reviewers and the company's managers.
    Decision,
    /// An open administrative escalation assignment, including the final owner handoff.
    EscalationDecision,
    /// A run waiting on a check of whether an uncertain action took effect.
    RunReconciliation,
    /// A run that failed in the last 7 days and has not been rerun.
    RunFailure,
    /// One binding's refused or failed admissions and schedule materializations in the last
    /// 7 days. They create no run and no event, so they refresh on the page's 30 s tick.
    BindingRefusal,
    /// A change-watcher auto-paused after repeated hard authentication failures.
    TriggerPaused,
    DeliveryFailure,
}

impl AttentionSourceKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::EscalationDecision => "escalation_decision",
            Self::RunReconciliation => "run_reconciliation",
            Self::RunFailure => "run_failure",
            Self::BindingRefusal => "binding_refusal",
            Self::TriggerPaused => "trigger_paused",
            Self::DeliveryFailure => "delivery_failure",
        }
    }
}

impl FromStr for AttentionSourceKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "decision" => Ok(Self::Decision),
            "escalation_decision" => Ok(Self::EscalationDecision),
            "run_reconciliation" => Ok(Self::RunReconciliation),
            "run_failure" => Ok(Self::RunFailure),
            "binding_refusal" => Ok(Self::BindingRefusal),
            "trigger_paused" => Ok(Self::TriggerPaused),
            "delivery_failure" => Ok(Self::DeliveryFailure),
            _ => Err(format!("invalid attention source kind '{value}'")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionView {
    MyWork,
    Unassigned,
    TeamWork,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "principal_id", rename_all = "snake_case")]
pub enum AttentionResponsibility {
    Principal(PrincipalId),
    ChannelTeam,
    External,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttentionItem {
    pub source_kind: AttentionSourceKind,
    pub source_id: Uuid,
    pub company_id: Uuid,
    /// `None` only for company-associated work, which owners and admins see.
    pub target: Option<AddressTarget>,
    pub thread_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub correlation_id: Option<CorrelationId>,
    /// Source-owned business status, not a copied lifecycle.
    pub state: String,
    pub responsibility: AttentionResponsibility,
    pub responsibility_label: String,
    pub title: String,
    pub next_action: String,
    pub priority: BusinessPriority,
    pub due_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub version: u64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Filled only after the application has proved channel visibility; `None` for a source with
    /// no page yet (runs and bindings get theirs in p09).
    pub href: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttentionCursor {
    pub as_of: DateTime<Utc>,
    pub due_rank: u8,
    pub priority_rank: u8,
    pub created_at: DateTime<Utc>,
    pub source_kind: AttentionSourceKind,
    pub source_id: Uuid,
}

impl AttentionCursor {
    pub fn for_item(item: &AttentionItem, as_of: DateTime<Utc>) -> Self {
        let due_rank = match item.due_at {
            Some(due) if due < as_of => 0,
            Some(due) if due <= as_of + chrono::Duration::hours(24) => 1,
            _ => 2,
        };
        Self {
            as_of,
            due_rank,
            priority_rank: item.priority.sort_rank(),
            created_at: item.created_at,
            source_kind: item.source_kind,
            source_id: item.source_id,
        }
    }
}

impl fmt::Display for AttentionCursor {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}~{}~{}~{}~{}~{}",
            self.as_of.timestamp_micros(),
            self.due_rank,
            self.priority_rank,
            self.created_at.timestamp_micros(),
            self.source_kind.as_str(),
            self.source_id
        )
    }
}

impl FromStr for AttentionCursor {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let invalid = || format!("invalid attention cursor '{value}'");
        let mut parts = value.split('~');
        let as_of = parse_micros(parts.next().ok_or_else(invalid)?)?;
        let due_rank = parts
            .next()
            .ok_or_else(invalid)?
            .parse::<u8>()
            .map_err(|_| invalid())?;
        let priority_rank = parts
            .next()
            .ok_or_else(invalid)?
            .parse::<u8>()
            .map_err(|_| invalid())?;
        let created_at = parse_micros(parts.next().ok_or_else(invalid)?)?;
        let source_kind = parts.next().ok_or_else(invalid)?.parse()?;
        let source_id =
            Uuid::parse_str(parts.next().ok_or_else(invalid)?).map_err(|_| invalid())?;
        if parts.next().is_some() || due_rank > 2 || priority_rank > 2 {
            return Err(invalid());
        }
        Ok(Self {
            as_of,
            due_rank,
            priority_rank,
            created_at,
            source_kind,
            source_id,
        })
    }
}

fn parse_micros(value: &str) -> Result<DateTime<Utc>, String> {
    let micros = value
        .parse::<i64>()
        .map_err(|_| "invalid attention cursor timestamp".to_string())?;
    DateTime::from_timestamp_micros(micros)
        .ok_or_else(|| "invalid attention cursor timestamp".to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttentionPage {
    pub items: Vec<AttentionItem>,
    pub next_cursor: Option<String>,
    pub as_of: DateTime<Utc>,
    /// Eligible rows examined after the cursor, capped at `MAX_WORKING_SET + 1`.
    pub working_set_size: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct AttentionQuery<'a> {
    pub company_id: Uuid,
    pub principal_id: PrincipalId,
    pub visible_channel_ids: &'a [Uuid],
    /// Whether the viewer is an owner or admin: their links reach the run pages behind failures,
    /// reconciliations and refusals.
    pub manager: bool,
    /// Whether company-associated items (no channel) are listed: an owner's or admin's, as on
    /// the decision page, unless the list is narrowed to one department's desks.
    pub company_items: bool,
    /// Direct inboxes are excluded from a view narrowed to one department's desks.
    pub direct_items: bool,
    pub view: AttentionView,
    pub cursor: Option<&'a AttentionCursor>,
    pub limit: usize,
}

impl AttentionQuery<'_> {
    pub const DEFAULT_LIMIT: usize = 50;
    pub const MAX_LIMIT: usize = 100;
    pub const MAX_WORKING_SET: usize = 1_000;

    pub fn clamped_limit(self) -> usize {
        self.limit.clamp(1, Self::MAX_LIMIT)
    }
}

/// The work list's sources over the same windows, for owners and admins (p08 D4.2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OperationalSummary {
    pub as_of: DateTime<Utc>,
    pub open_decision_count: i64,
    pub oldest_open_decision_age_seconds: Option<f64>,
    pub runs_awaiting_reconciliation: i64,
    /// Failed in the last 7 days and not rerun.
    pub failed_run_count: i64,
    /// Refused or failed admissions and schedule materializations in the last 7 days.
    pub binding_refusal_count: i64,
    pub permanent_delivery_failure_count: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_round_trips_every_sort_component() {
        // Every kind, because `Display`/`FromStr` split on `~` and a source kind that carried one
        // would silently truncate the cursor rather than fail to parse.
        for source_kind in [
            AttentionSourceKind::Decision,
            AttentionSourceKind::EscalationDecision,
            AttentionSourceKind::RunReconciliation,
            AttentionSourceKind::RunFailure,
            AttentionSourceKind::BindingRefusal,
            AttentionSourceKind::TriggerPaused,
            AttentionSourceKind::DeliveryFailure,
        ] {
            let cursor = AttentionCursor {
                as_of: DateTime::parse_from_rfc3339("2026-09-07T10:00:00.123456Z")
                    .unwrap()
                    .with_timezone(&Utc),
                due_rank: 1,
                priority_rank: 0,
                created_at: DateTime::parse_from_rfc3339("2026-09-01T09:30:00Z")
                    .unwrap()
                    .with_timezone(&Utc),
                source_kind,
                source_id: Uuid::new_v4(),
            };
            assert_eq!(
                cursor.to_string().parse::<AttentionCursor>().unwrap(),
                cursor
            );
            assert_eq!(source_kind.as_str().parse(), Ok(source_kind));
        }
    }

    /// The legacy kinds are gone (p08 D4.2), so a cursor minted before B4a is refused.
    #[test]
    fn legacy_source_kinds_do_not_parse() {
        for value in [
            "task",
            "handoff",
            "thread_handoff",
            "approval",
            "response_review",
            "delegation_decision",
            "",
        ] {
            assert_eq!(
                value.parse::<AttentionSourceKind>(),
                Err(format!("invalid attention source kind '{value}'")),
            );
        }
    }

    #[test]
    fn cursor_rejects_unknown_ranks_and_trailing_data() {
        let id = Uuid::new_v4();
        assert!(
            format!("1~3~0~1~decision~{id}")
                .parse::<AttentionCursor>()
                .is_err()
        );
        assert!(
            format!("1~0~0~1~decision~{id}~extra")
                .parse::<AttentionCursor>()
                .is_err()
        );
    }
}
