use crate::entities::access_level::AccessLevel;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    app_error::{AppError, AppResult},
    application::transport::lease::{ExecutionLease, WorkerId},
    entities::meeting::{MeetingJoinUrl, ScopedMeeting},
};

use super::{
    dispatch::{DispatchClaim, MeetingActor, MeetingTarget, allow_effect, bad_request},
    ports::{MeetingEffect, MeetingEgressPolicy},
};

pub(crate) const MAX_PAGES: usize = 20;
pub(crate) const PAGE_SIZE: usize = 100;
pub(crate) const MAX_TOTAL_PAGE_BYTES: usize = 10 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalendarProvider {
    GoogleCalendar,
    MicrosoftOutlook,
}

impl CalendarProvider {
    pub const fn code(self) -> &'static str {
        match self {
            Self::GoogleCalendar => "google_calendar",
            Self::MicrosoftOutlook => "microsoft_outlook",
        }
    }
    pub const fn origin(self) -> &'static str {
        match self {
            Self::GoogleCalendar => "https://www.googleapis.com",
            Self::MicrosoftOutlook => "https://graph.microsoft.com",
        }
    }
    pub fn from_code(value: &str) -> AppResult<Self> {
        match value {
            "google_calendar" => Ok(Self::GoogleCalendar),
            "microsoft_outlook" => Ok(Self::MicrosoftOutlook),
            _ => Err(bad_request("Unsupported calendar provider.")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JoinMode {
    SelectedEventsOnly,
    MatchingTitlePrefix,
    AllOwnedMeetingsWithLink,
}

impl JoinMode {
    pub const fn code(self) -> &'static str {
        match self {
            Self::SelectedEventsOnly => "selected_events_only",
            Self::MatchingTitlePrefix => "matching_title_prefix",
            Self::AllOwnedMeetingsWithLink => "all_owned_meetings_with_link",
        }
    }

    pub fn from_code(mode: &str) -> AppResult<Self> {
        match mode {
            "selected_events_only" => Ok(Self::SelectedEventsOnly),
            "matching_title_prefix" => Ok(Self::MatchingTitlePrefix),
            "all_owned_meetings_with_link" => Ok(Self::AllOwnedMeetingsWithLink),
            _ => Err(bad_request("Unknown calendar selection rule.")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectionKind {
    Event,
    Series,
    ExcludeOccurrence,
}

impl SelectionKind {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Event => "event",
            Self::Series => "series",
            Self::ExcludeOccurrence => "exclude_occurrence",
        }
    }

    pub fn from_code(value: &str) -> AppResult<Self> {
        match value {
            "event" => Ok(Self::Event),
            "series" => Ok(Self::Series),
            "exclude_occurrence" => Ok(Self::ExcludeOccurrence),
            _ => Err(bad_request("Unknown calendar selection.")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalendarSelection {
    pub kind: SelectionKind,
    pub key: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalendarRuleInput {
    pub id: Uuid,
    pub expected_revision: Option<i64>,
    pub provider: CalendarProvider,
    pub account_id: Uuid,
    pub account_authorization: i64,
    pub calendar_id: String,
    pub target: MeetingTarget,
    pub mode: JoinMode,
    pub title_prefix: Option<String>,
    pub selections: Vec<CalendarSelection>,
    pub consent_confirmed: bool,
}

impl CalendarRuleInput {
    pub fn validate(&self) -> AppResult<()> {
        self.target.validate()?;
        if self.mode == JoinMode::AllOwnedMeetingsWithLink && self.calendar_id != "primary" {
            return Err(bad_request(
                "Owned meetings require the connected account's primary calendar.",
            ));
        }

        if self.id.is_nil()
            || self.target.thread_id.is_some()
            || self.account_id.is_nil()
            || self.account_authorization <= 0
            || !self.consent_confirmed
            || !bounded_identifier(&self.calendar_id)
            || self.mode == JoinMode::MatchingTitlePrefix
                && !self.title_prefix.as_ref().is_some_and(|text| {
                    !text.trim().is_empty()
                        && text.len() <= 128
                        && !text.chars().any(char::is_control)
                })
            || self.mode != JoinMode::MatchingTitlePrefix && self.title_prefix.is_some()
            || self.selections.len() > 2000
            || self.selections.iter().any(|entry| {
                entry.key.is_empty()
                    || entry.key.len() > 1200
                    || entry.key.chars().any(char::is_control)
            })
            || self.selections.iter().collect::<BTreeSet<_>>().len() != self.selections.len()
        {
            return Err(bad_request(
                "Invalid calendar consent, filter or selections.",
            ));
        }
        Ok(())
    }
}

pub(crate) fn bounded_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 1024
        && value != "."
        && value != ".."
        && !value
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | '%'))
}

#[derive(Debug, Serialize)]
pub struct CalendarRuleView {
    pub id: Uuid,
    pub revision: i64,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct CalendarRule {
    pub id: Uuid,
    pub actor: MeetingActor,
    pub provider: CalendarProvider,
    pub account_id: Uuid,
    pub grant_id: Uuid,
    pub account_authorization: i64,
    pub grant_revision: i64,
    pub revision: i64,
    pub calendar_id: String,
    pub mode: JoinMode,
    pub title_prefix: Option<String>,
    pub selections: Vec<CalendarSelection>,
}

impl CalendarRule {
    pub fn selects(&self, occurrence: &Occurrence) -> bool {
        if occurrence.cancelled || occurrence.disqualified || occurrence.link.is_none() {
            return false;
        }
        if self.selections.iter().any(|choice| {
            choice.kind == SelectionKind::ExcludeOccurrence && choice.key == occurrence.key
        }) {
            return false;
        }
        match self.mode {
            JoinMode::SelectedEventsOnly => {
                self.selections.iter().any(|choice| match choice.kind {
                    SelectionKind::Event => {
                        choice.key == occurrence.key || choice.key == occurrence.event_id
                    }
                    SelectionKind::Series => {
                        occurrence.series_id.as_deref() == Some(choice.key.as_str())
                    }
                    SelectionKind::ExcludeOccurrence => false,
                })
            }
            JoinMode::MatchingTitlePrefix => self.title_prefix.as_ref().is_some_and(|prefix| {
                occurrence
                    .title
                    .as_ref()
                    .is_some_and(|title| title.starts_with(prefix))
            }),
            JoinMode::AllOwnedMeetingsWithLink => occurrence.owned,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarWindow {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy)]
pub struct CalendarClaim {
    pub lease: ExecutionLease<Uuid>,
    pub revision: i64,
    pub window: CalendarWindow,
}

#[derive(Clone)]
pub struct Occurrence {
    pub key: String,
    pub event_id: String,
    pub series_id: Option<String>,
    pub start: Option<DateTime<Utc>>,
    pub title: Option<String>,
    pub link: Option<MeetingJoinUrl>,
    pub cancelled: bool,
    pub disqualified: bool,
    pub owned: bool,
}

pub struct CalendarPage {
    pub events: Vec<Occurrence>,
    pub next: Option<SecretString>,
    pub body_bytes: usize,
}

#[derive(Debug, Clone)]
pub struct DispatchOccurrence {
    pub meeting: ScopedMeeting,
    pub event_id: String,
    pub key: String,
    pub start: DateTime<Utc>,
    pub schedule_revision: i64,
    pub rule: CalendarRule,
}

#[derive(Clone)]
pub struct PrejoinProof {
    pub occurrence: DispatchOccurrence,
    pub event: Occurrence,
}

pub enum Prejoin {
    Manual,
    Verified(PrejoinProof),
    Retry,
    Expired,
}

#[async_trait]
pub trait PrejoinCalendar: Send + Sync {
    async fn prejoin(&self, claim: DispatchClaim) -> AppResult<Prejoin>;
}

#[async_trait]
pub trait CalendarAuthorizations: Send + Sync {
    async fn configure(
        &self,
        actor: MeetingActor,
        input: CalendarRuleInput,
    ) -> AppResult<CalendarRuleView>;
    async fn revoke(&self, actor: MeetingActor, rule: Uuid, revision: i64) -> AppResult<()>;
}

#[async_trait]
pub trait CalendarStore: Send + Sync {
    async fn claim_calendar(
        &self,
        owner: WorkerId,
    ) -> AppResult<Option<(CalendarClaim, CalendarRule)>>;
    async fn calendar_live(&self, claim: CalendarClaim, rule: &CalendarRule) -> AppResult<bool>;
    async fn cancel_observed(
        &self,
        claim: CalendarClaim,
        rule: &CalendarRule,
        event: &Occurrence,
    ) -> AppResult<()>;
    async fn finish_scan(
        &self,
        claim: CalendarClaim,
        rule: &CalendarRule,
        events: Vec<Occurrence>,
    ) -> AppResult<()>;
    async fn retry_scan(&self, claim: CalendarClaim, rule: &CalendarRule) -> AppResult<()>;
    async fn dispatch_occurrence(
        &self,
        claim: DispatchClaim,
    ) -> AppResult<Option<DispatchOccurrence>>;
    async fn apply_prejoin_change(
        &self,
        claim: DispatchClaim,
        occurrence: &DispatchOccurrence,
        event: &Occurrence,
    ) -> AppResult<()>;
}

#[derive(Clone, Debug, Serialize)]
pub struct CalendarAccountChoice {
    pub id: Uuid,
    pub provider: CalendarProvider,
    pub label: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct CalendarBrowseOccurrence {
    pub key: String,
    pub series: Option<String>,
    pub title: String,
    pub start: DateTime<Utc>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CalendarBrowsePage {
    pub account: Uuid,
    pub account_authorization: i64,
    pub provider: CalendarProvider,
    pub current_rule: Option<CalendarBrowseRule>,
    pub occurrences: Vec<CalendarBrowseOccurrence>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CalendarBrowseRule {
    pub id: Uuid,
    pub revision: i64,
    pub enabled: bool,
    pub target: Option<MeetingTarget>,
    pub access_level: AccessLevel,
    pub selections: Vec<CalendarSelection>,
}

#[async_trait]
pub trait CalendarBrowser: Send + Sync {
    async fn accounts(&self, actor: MeetingActor) -> AppResult<Vec<CalendarAccountChoice>>;
    async fn browse_primary(
        &self,
        actor: MeetingActor,
        account: Uuid,
    ) -> AppResult<CalendarBrowsePage>;
}

#[derive(Clone, Copy)]
pub enum CalendarOwnership {
    Browse,
    Scan(CalendarClaim),
    Prejoin {
        claim: DispatchClaim,
        schedule_revision: i64,
    },
}

#[async_trait]
pub trait CalendarReader: Send + Sync {
    async fn page(
        &self,
        rule: &CalendarRule,
        claim: CalendarClaim,
        cursor: Option<&SecretString>,
    ) -> AppResult<CalendarPage>;
    async fn event(
        &self,
        rule: &CalendarRule,
        claim: DispatchClaim,
        occurrence: &DispatchOccurrence,
    ) -> AppResult<Option<Occurrence>>;
}

pub struct MeetingCalendarSync {
    pub store: Arc<dyn CalendarStore>,
    pub reader: Arc<dyn CalendarReader>,
    pub policy: Arc<dyn MeetingEgressPolicy>,
    pub owner: WorkerId,
}

impl MeetingCalendarSync {
    pub async fn step(&self) -> AppResult<bool> {
        let Some((claim, rule)) = self.store.claim_calendar(self.owner).await? else {
            return Ok(false);
        };
        let process = async {
            let events = tokio::time::timeout(Duration::from_secs(40), self.scan(claim, &rule))
                .await
                .map_err(|_| calendar_unavailable())??;
            self.store.finish_scan(claim, &rule, events).await
        };
        let settled = tokio::select! {
            result = tokio::time::timeout(Duration::from_secs(50), process) => matches!(result, Ok(Ok(()))),
            result = self.wait_for_loss(claim,&rule) => { result?; true },
        };
        if !settled {
            tokio::time::timeout(Duration::from_secs(5), self.store.retry_scan(claim, &rule))
                .await
                .map_err(|_| calendar_unavailable())??;
        }
        Ok(true)
    }

    async fn scan(&self, claim: CalendarClaim, rule: &CalendarRule) -> AppResult<Vec<Occurrence>> {
        use secrecy::ExposeSecret;
        use sha2::{Digest, Sha256};
        let mut events = BTreeMap::new();
        let mut cursor = None::<SecretString>;
        let mut cursors = BTreeSet::new();
        let mut total_bytes = 0usize;
        for _ in 0..MAX_PAGES {
            allow_effect(
                self.policy.as_ref(),
                rule.actor.company,
                MeetingEffect::Calendar,
            )
            .await?;
            let page = self.reader.page(rule, claim, cursor.as_ref()).await?;
            total_bytes = total_bytes.saturating_add(page.body_bytes);
            if total_bytes > MAX_TOTAL_PAGE_BYTES || page.events.len() > PAGE_SIZE {
                return Err(calendar_unavailable());
            }
            for event in page.events {
                if event.cancelled {
                    self.store.cancel_observed(claim, rule, &event).await?;
                }
                if let Some(previous) = events.insert(event.key.clone(), event.clone()) {
                    let previous: Occurrence = previous;
                    if previous.start != event.start
                        || previous.event_id != event.event_id
                        || previous.cancelled != event.cancelled
                        || previous.disqualified != event.disqualified
                        || previous.owned != event.owned
                        || previous.title != event.title
                        || previous.series_id != event.series_id
                        || previous.link.as_ref().map(MeetingJoinUrl::provider_value)
                            != event.link.as_ref().map(MeetingJoinUrl::provider_value)
                    {
                        return Err(calendar_unavailable());
                    }
                }
            }
            let Some(next) = page.next else {
                return Ok(events.into_values().collect());
            };
            let hash: [u8; 32] = Sha256::digest(next.expose_secret().as_bytes()).into();
            if !cursors.insert(hash) {
                return Err(calendar_unavailable());
            }
            cursor = Some(next);
        }
        Err(calendar_unavailable())
    }

    async fn wait_for_loss(&self, claim: CalendarClaim, rule: &CalendarRule) -> AppResult<()> {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if !self.store.calendar_live(claim, rule).await? {
                return Ok(());
            }
        }
    }

    pub async fn run(self: Arc<Self>, stop: CancellationToken) {
        super::run_worker(&stop, || self.step()).await;
    }
}

#[async_trait]
impl PrejoinCalendar for MeetingCalendarSync {
    async fn prejoin(&self, claim: DispatchClaim) -> AppResult<Prejoin> {
        let stored = match self.store.dispatch_occurrence(claim).await {
            Ok(Some(stored)) => stored,
            Ok(None) => return Ok(Prejoin::Manual),
            Err(AppError::NotFound(_)) => return Ok(Prejoin::Expired),
            Err(error) => return Err(error),
        };
        if stored.start <= Utc::now() {
            return Ok(Prejoin::Expired);
        }
        if !matches!(
            allow_effect(
                self.policy.as_ref(),
                stored.rule.actor.company,
                MeetingEffect::Calendar
            )
            .await,
            Ok(())
        ) {
            return Ok(Prejoin::Retry);
        }
        let event = match tokio::time::timeout(
            Duration::from_secs(15),
            self.reader.event(&stored.rule, claim, &stored),
        )
        .await
        {
            Ok(Ok(Some(event))) if event.key == stored.key => event,
            _ => return Ok(Prejoin::Retry),
        };
        if event.start != Some(stored.start) || !stored.rule.selects(&event) {
            self.store
                .apply_prejoin_change(claim, &stored, &event)
                .await?;
            return Ok(Prejoin::Retry);
        }
        Ok(Prejoin::Verified(PrejoinProof {
            occurrence: stored,
            event,
        }))
    }
}

pub(crate) fn calendar_unavailable() -> AppError {
    AppError::ServiceUnavailable("Calendar evidence is unavailable.".into())
}
