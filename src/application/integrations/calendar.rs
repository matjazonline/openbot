//! Typed contracts for Google's primary-calendar tools.
use super::manifests::{GoogleMailboxAddress, GoogleMcpTool};
use crate::domain::integrations::{IntegrationError, IntegrationResult};
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeDelta, TimeZone, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const WALL_TIME: &str = "%Y-%m-%dT%H:%M:%S";
const MAX_PARTICIPANTS: usize = 16;
const MAX_MINUTES: i64 = 480;

fn denied() -> IntegrationError {
    IntegrationError::Denied
}

fn text(value: &Value, limit: usize) -> IntegrationResult<&str> {
    value
        .as_str()
        .filter(|text| !text.trim().is_empty() && text.len() <= limit)
        .filter(|text| !text.chars().any(char::is_control))
        .ok_or_else(denied)
}

fn closed(arguments: &Value, allowed: &[&str]) -> IntegrationResult<()> {
    if !arguments
        .as_object()
        .is_some_and(|fields| fields.keys().all(|key| allowed.contains(&key.as_str())))
    {
        return Err(denied());
    }
    Ok(())
}

pub(crate) fn event_id(value: &Value) -> IntegrationResult<&str> {
    let id = text(value, 1024)?;
    if !id
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
    {
        return Err(denied());
    }
    Ok(id)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Window {
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    zone: Tz,
}

impl Window {
    pub(crate) fn parse(arguments: &Value) -> IntegrationResult<Self> {
        let zone: Tz = text(&arguments["timeZone"], 128)?
            .parse()
            .map_err(|_| denied())?;
        let start = wall_time(text(&arguments["startTime"], 19)?, zone)?;
        let end = wall_time(text(&arguments["endTime"], 19)?, zone)?;
        if end <= start {
            return Err(denied());
        }
        Ok(Self { start, end, zone })
    }

    pub(crate) fn parse_for_input(arguments: &Value) -> crate::app_error::AppResult<Self> {
        Self::parse(arguments).map_err(|_| {
            crate::app_error::AppError::BadRequest(
                "Choose start and end times that occur once in the selected time zone. The end must follow the start.".into(),
            )
        })
    }

    fn duration(self) -> TimeDelta {
        self.end - self.start
    }

    fn exact_minutes(self) -> IntegrationResult<i64> {
        let elapsed = self.duration();
        let minutes = elapsed.num_minutes();
        if !(1..=MAX_MINUTES).contains(&minutes) || elapsed != TimeDelta::minutes(minutes) {
            return Err(denied());
        }
        Ok(minutes)
    }

    fn contains(self, start: DateTime<Utc>, end: DateTime<Utc>) -> bool {
        self.start <= start && start < end && end <= self.end
    }

    fn request_time(self, instant: DateTime<Utc>) -> String {
        instant
            .with_timezone(&self.zone)
            .format(WALL_TIME)
            .to_string()
    }

    fn display_interval(self, start: DateTime<Utc>, end: DateTime<Utc>) -> (String, String) {
        let start = start.with_timezone(&self.zone);
        let end = end.with_timezone(&self.zone);
        let format = if [start, end].iter().any(|instant| {
            self.zone
                .from_local_datetime(&instant.naive_local())
                .single()
                .is_none()
        }) {
            "%Y-%m-%dT%H:%M:%S%.f%:z"
        } else {
            "%Y-%m-%dT%H:%M:%S%.f"
        };
        (
            start.format(format).to_string(),
            end.format(format).to_string(),
        )
    }
}

fn wall_time(value: &str, zone: Tz) -> IntegrationResult<DateTime<Utc>> {
    let local = NaiveDateTime::parse_from_str(value, WALL_TIME).map_err(|_| denied())?;
    if local.format(WALL_TIME).to_string() != value {
        return Err(denied());
    }
    zone.from_local_datetime(&local)
        .single()
        .map(|instant| instant.with_timezone(&Utc))
        .ok_or_else(denied)
}

fn addresses<'a>(
    entries: impl Iterator<Item = &'a Value>,
) -> IntegrationResult<BTreeSet<GoogleMailboxAddress>> {
    let mut addresses = BTreeSet::new();
    for entry in entries {
        if addresses.len() >= MAX_PARTICIPANTS
            || !addresses.insert(GoogleMailboxAddress::parse(text(entry, 254)?)?)
        {
            return Err(denied());
        }
    }
    Ok(addresses)
}

pub(crate) struct Suggestion {
    window: Window,
    people: BTreeSet<GoogleMailboxAddress>,
    minutes: i64,
}

impl Suggestion {
    pub(crate) fn parse(args: &Value) -> IntegrationResult<Self> {
        closed(
            args,
            &[
                "attendeeEmails",
                "startTime",
                "endTime",
                "timeZone",
                "durationMinutes",
            ],
        )?;
        let window = Window::parse(args)?;
        let minutes = args["durationMinutes"]
            .as_i64()
            .filter(|minutes| (1..=MAX_MINUTES).contains(minutes))
            .ok_or_else(denied)?;
        if !(TimeDelta::minutes(minutes)..=TimeDelta::days(7)).contains(&window.duration()) {
            return Err(denied());
        }
        let people = addresses(args["attendeeEmails"].as_array().ok_or_else(denied)?.iter())?;
        if people.is_empty() {
            return Err(denied());
        }
        Ok(Self {
            window,
            people,
            minutes,
        })
    }

    pub(crate) fn check_owner(&self, owner: &GoogleMailboxAddress) -> IntegrationResult<()> {
        self.people.contains(owner).then_some(()).ok_or_else(denied)
    }

    pub(crate) fn result(&self, envelope: &Value) -> IntegrationResult<Availability> {
        let result = structured(envelope)?;
        let omitted = addresses(repeated(result, "omittedAttendees", MAX_PARTICIPANTS)?.iter())?;
        if !self.people.is_superset(&omitted) {
            return Err(denied());
        }
        let mut slots = Vec::new();
        for entry in repeated(result, "timeSlots", 100)? {
            let start = timed(&entry["start"])?;
            let end = timed(&entry["end"])?;
            if !self.window.contains(start, end) || end - start < TimeDelta::minutes(self.minutes) {
                return Err(denied());
            }
            slots.push((start, end));
        }
        if omitted.is_empty() {
            slots.sort_unstable();
            slots.dedup();
            Ok(Availability::Checked {
                window: self.window,
                slots,
            })
        } else {
            Ok(Availability::Unknown(omitted))
        }
    }

    fn arguments(&self) -> Value {
        json!({
            "attendeeEmails": self.people.iter().map(GoogleMailboxAddress::as_str).collect::<Vec<_>>(),
            "startTime": self.window.request_time(self.window.start),
            "endTime": self.window.request_time(self.window.end),
            "timeZone": self.window.zone.name(),
            "durationMinutes": self.minutes,
        })
    }
}

pub(crate) enum Availability {
    Unknown(BTreeSet<GoogleMailboxAddress>),
    Checked {
        window: Window,
        slots: Vec<(DateTime<Utc>, DateTime<Utc>)>,
    },
}

impl Availability {
    pub(crate) fn verified_exact(&self) -> bool {
        matches!(self, Self::Checked { window, slots }
            if slots.iter().any(|&(start, end)| start == window.start && end == window.end))
    }

    pub(crate) fn reply(&self) -> Option<String> {
        let Self::Checked { window, slots } = self else {
            return None;
        };
        if slots.is_empty() {
            return None;
        }
        let mut reply = format!(
            "I can suggest these times ({}) for our meeting:",
            window.zone.name()
        );
        for &(start, end) in slots.iter().take(3) {
            let (start, end) = window.display_interval(start, end);
            reply.push_str(&format!("\n- {start} to {end}"));
        }
        Some(reply)
    }

    pub(crate) fn projection(&self) -> Value {
        match self {
            Self::Unknown(omitted) => json!({
                "status": "unknown",
                "omitted_attendees": omitted.iter().map(GoogleMailboxAddress::as_str).collect::<Vec<_>>(),
            }),
            Self::Checked { slots, .. } if slots.is_empty() => {
                json!({"status":"no_matching_suggestion"})
            }
            Self::Checked { window, slots } => json!({
                "status":"verified",
                "time_zone":window.zone.name(),
                "slots":slots.iter().take(3).map(|&(start,end)| {
                    let (start, end) = window.display_interval(start, end);
                    json!({"start":start,"end":end})
                }).collect::<Vec<_>>()
            }),
        }
    }
}

fn structured(envelope: &Value) -> IntegrationResult<&Value> {
    if envelope["isError"] == true || !envelope["structuredContent"].is_object() {
        return Err(denied());
    }
    Ok(&envelope["structuredContent"])
}

/// The documented repeated fields are omitted on an empty protobuf list.
fn repeated<'a>(object: &'a Value, key: &str, limit: usize) -> IntegrationResult<&'a [Value]> {
    match object.get(key) {
        None => Ok(&[]),
        Some(value) => value
            .as_array()
            .filter(|values| values.len() <= limit)
            .map(Vec::as_slice)
            .ok_or_else(denied),
    }
}

fn zone(value: &Value) -> IntegrationResult<Tz> {
    text(value, 128)?.parse().map_err(|_| denied())
}

fn timed(value: &Value) -> IntegrationResult<DateTime<Utc>> {
    if value.get("date").is_some() {
        return Err(denied());
    }
    let timestamp = text(&value["dateTime"], 64)?;
    let explicit_zone = value.get("timeZone").map(zone).transpose()?;
    match DateTime::parse_from_rfc3339(timestamp) {
        Ok(instant) => Ok(instant.with_timezone(&Utc)),
        Err(_) => wall_time(timestamp, explicit_zone.ok_or_else(denied)?),
    }
}

fn date(value: &Value) -> IntegrationResult<NaiveDate> {
    if value.get("dateTime").is_some() {
        return Err(denied());
    }
    NaiveDate::parse_from_str(text(&value["date"], 10)?, "%Y-%m-%d").map_err(|_| denied())
}

pub(crate) fn list_args(value: &Value) -> IntegrationResult<()> {
    closed(
        value,
        &["startTime", "endTime", "timeZone", "pageSize", "pageToken"],
    )?;
    if value["pageSize"].as_u64() != Some(10) {
        return Err(denied());
    }
    Window::parse(value)?;
    if let Some(cursor) = value.get("pageToken") {
        text(cursor, 4096)?;
    }
    Ok(())
}

fn calendar_day_or_time(value: &Value, display: Window) -> IntegrationResult<Value> {
    let time_zone = value.get("timeZone").map(zone).transpose()?;
    if value.get("date").is_some() {
        return Ok(
            json!({"date": date(value)?.to_string(), "time_zone": time_zone.map(|z| z.name())}),
        );
    }
    let instant = timed(value)?;
    let (local, _) = display.display_interval(instant, instant);
    Ok(json!({"local": local, "time_zone": display.zone.name(),
        "original_time_zone":time_zone.map(|z| z.name())}))
}

fn event(value: &Value, display: Window) -> IntegrationResult<Value> {
    let id = event_id(&value["id"])?;
    let status = value.get("status").map(|v| text(v, 40)).transpose()?;
    let availability = value.get("availability").map(|v| text(v, 40)).transpose()?;
    let recurring = value.get("recurringEventId").map(event_id).transpose()?;
    let original = value
        .get("originalStartTime")
        .map(|v| calendar_day_or_time(v, display))
        .transpose()?;
    let start = &value["start"];
    let end = &value["end"];
    let range = match (start.is_null(), end.is_null(), start.get("date").is_some()) {
        (true, true, _) if matches!(status, Some("CANCELLED" | "cancelled")) => None,
        (false, false, true) if date(start)? < date(end)? => Some([
            calendar_day_or_time(start, display)?,
            calendar_day_or_time(end, display)?,
        ]),
        (false, false, false) if timed(start)? < timed(end)? => Some([
            calendar_day_or_time(start, display)?,
            calendar_day_or_time(end, display)?,
        ]),
        _ => return Err(denied()),
    };
    Ok(
        json!({"id":id,"status":status,"availability":availability,"range":range,
        "recurring_event_id":recurring,"original_start_time":original,
        "summary":value.get("summary").map(|v| text(v, 4096)).transpose()?}),
    )
}

pub(crate) fn list_result(envelope: &Value, args: &Value) -> IntegrationResult<Value> {
    let result = structured(envelope)?;
    let display = Window::parse(args)?;
    let events = repeated(result, "events", 10)?
        .iter()
        .map(|value| event(value, display))
        .collect::<IntegrationResult<Vec<_>>>()?;
    let continuation = result.get("nextPageToken");
    let next = continuation.and_then(|value| text(value, 4096).ok());
    let repeated = next.is_some() && next == args["pageToken"].as_str();
    Ok(
        json!({"events":events,"next_page_token":if repeated { None } else { next },
        "repeated_cursor":repeated,"partial":continuation.is_some(),"time_zone":display.zone.name()}),
    )
}

pub(crate) fn selected_event(
    envelope: &Value,
    expected: &Value,
    display: &Value,
) -> IntegrationResult<Value> {
    let result = structured(envelope)?;
    if event_id(&result["id"])? != event_id(expected)? {
        return Err(denied());
    }
    event(result, Window::parse(display)?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Attendee {
    email: Value,
}

pub(crate) struct Booking {
    window: Window,
    guests: BTreeSet<GoogleMailboxAddress>,
}

impl Booking {
    pub(crate) fn parse(args: &Value) -> IntegrationResult<Self> {
        closed(
            args,
            &[
                "summary",
                "startTime",
                "endTime",
                "timeZone",
                "attendees",
                "notificationLevel",
            ],
        )?;
        text(&args["summary"], 1024)?;
        let attendees: Vec<Attendee> =
            serde_json::from_value(args["attendees"].clone()).map_err(|_| denied())?;
        let guests = addresses(attendees.iter().map(|attendee| &attendee.email))?;
        let valid_notification = match args["notificationLevel"].as_str() {
            Some("NONE") => true,
            Some("EXTERNAL_ONLY" | "ALL") => !guests.is_empty(),
            _ => false,
        };
        if !valid_notification || guests.len() >= MAX_PARTICIPANTS {
            return Err(denied());
        }
        let window = Window::parse(args)?;
        window.exact_minutes()?;
        Ok(Self { window, guests })
    }

    pub(crate) fn guard(&self, owner: GoogleMailboxAddress) -> IntegrationResult<Value> {
        let mut people = self.guests.clone();
        if !people.insert(owner) {
            return Err(denied());
        }
        Ok(Suggestion {
            window: self.window,
            people,
            minutes: self.window.exact_minutes()?,
        }
        .arguments())
    }

    pub(crate) fn receipt(
        &self,
        envelope: &Value,
        owner: &GoogleMailboxAddress,
    ) -> IntegrationResult<Value> {
        let event = structured(envelope)?;
        let id = event_id(&event["id"])?;
        if !matches!(event["status"].as_str(), Some("confirmed" | "CONFIRMED"))
            || timed(&event["start"])? != self.window.start
            || timed(&event["end"])? != self.window.end
        {
            return Err(denied());
        }
        validate_receipt_people(event, owner, &self.guests)?;
        let link = event["htmlLink"].as_str().and_then(safe_event_link);
        Ok(json!({"id":id,"link":link}))
    }
}

fn validate_receipt_people(
    event: &Value,
    owner: &GoogleMailboxAddress,
    approved_guests: &BTreeSet<GoogleMailboxAddress>,
) -> IntegrationResult<()> {
    for principal in ["creator", "organizer"]
        .into_iter()
        .filter_map(|key| event.get(key))
    {
        if GoogleMailboxAddress::parse(text(&principal["email"], 254)?)? != *owner
            || !flag_matches(principal, "self", true)
        {
            return Err(denied());
        }
    }
    if event.get("attendees").is_none() {
        return Ok(());
    }

    let attendees = repeated(event, "attendees", MAX_PARTICIPANTS)?;
    let mut actual = addresses(attendees.iter().map(|attendee| &attendee["email"]))?;
    for attendee in attendees {
        let address = GoogleMailboxAddress::parse(text(&attendee["email"], 254)?)?;
        let is_owner = &address == owner;
        if !flag_matches(attendee, "self", is_owner)
            || !flag_matches(attendee, "organizer", is_owner)
        {
            return Err(denied());
        }
    }
    // Calendar may add the primary organizer to the attendee list.
    actual.remove(owner);
    if &actual != approved_guests {
        return Err(denied());
    }
    Ok(())
}

fn flag_matches(value: &Value, flag: &str, expected: bool) -> bool {
    value
        .get(flag)
        .is_none_or(|value| value.as_bool() == Some(expected))
}

fn safe_event_link(value: &str) -> Option<String> {
    let link = url::Url::parse(value).ok()?;
    (link.scheme() == "https"
        && link.host_str() == Some("calendar.google.com")
        && link.port().is_none()
        && link.username().is_empty()
        && link.password().is_none())
    .then(|| link.into())
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CalendarEvidence {
    pub owner: String,
    pub subject: crate::domain::integrations::ExternalSubject,
    pub guard: Option<CalendarGuard>,
    pub display_window: Option<Value>,
}

impl std::fmt::Debug for CalendarEvidence {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("CalendarEvidence").finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CalendarGuard {
    pub input_schema: Value,
    pub output_schema: Value,
    pub operation_version: uuid::Uuid,
    pub policy: crate::application::agent::ApprovedActionPolicy,
    pub arguments: super::OperationArguments,
    pub predecessor_receipt: crate::domain::integrations::AppPolicyDigest,
}

impl std::fmt::Debug for CalendarGuard {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("CalendarGuard").finish_non_exhaustive()
    }
}

impl CalendarGuard {
    pub(crate) fn validate(
        &self,
        event: &Value,
        owner: GoogleMailboxAddress,
    ) -> IntegrationResult<()> {
        use crate::application::agent::{ActionEffect, ActionRecovery};
        let expected = Booking::parse(event)?.guard(owner)?;
        if self.arguments.value() != &expected
            || self.operation_version.is_nil()
            || self.policy.policy_revision == 0
            || self.policy.effect != ActionEffect::Read
            || self.policy.recovery != ActionRecovery::Reconcile
            || self.policy.capability.as_str() != "mcp.suggest_time"
        {
            return Err(denied());
        }
        let tool = self.target()?;
        tool.validate()?;
        super::screening::inspect(self.arguments.value())
    }

    pub(crate) fn target(&self) -> IntegrationResult<super::OperationTarget> {
        Ok(super::OperationTarget::Mcp {
            tool: "suggest_time".to_owned().try_into().map_err(|_| denied())?,
            input_schema: self.input_schema.clone(),
            output_schema: Some(self.output_schema.clone()),
        })
    }
}

pub(super) fn validate_invocation(i: &super::AuthorizedInvocation) -> IntegrationResult<()> {
    let calendar = i.authorization.destination.as_str() == super::manifests::CALENDAR_MCP_ENDPOINT;
    match (&i.calendar, calendar) {
        (Some(evidence), true) => {
            let owner = GoogleMailboxAddress::parse(&evidence.owner)?;
            super::screening::inspect(&serde_json::json!(evidence.owner))?;
            super::screening::inspect(&serde_json::json!(evidence.subject))?;
            let super::OperationTarget::Mcp { tool, .. } = &i.target else {
                return Err(IntegrationError::Denied);
            };
            if i.operation.as_str() != tool.as_str() {
                return Err(IntegrationError::Denied);
            }
            match (tool.as_str(), &evidence.guard) {
                ("create_event", Some(guard)) => guard.validate(i.arguments.value(), owner)?,
                ("suggest_time", None) => {
                    Suggestion::parse(i.arguments.value())?.check_owner(&owner)?
                }
                ("list_events" | "get_event", None) => {}
                _ => return Err(IntegrationError::Denied),
            }
        }
        (None, false) => {}
        _ => return Err(IntegrationError::Denied),
    }
    Ok(())
}

pub(super) fn validate_arguments(tool: GoogleMcpTool, args: &Value) -> IntegrationResult<()> {
    match tool {
        GoogleMcpTool::ListEvents => list_args(args),
        GoogleMcpTool::GetEvent => {
            closed(args, &["eventId"])?;
            event_id(&args["eventId"]).map(|_| ())
        }
        GoogleMcpTool::SuggestTime => Suggestion::parse(args).map(|_| ()),
        GoogleMcpTool::CreateEvent => Booking::parse(args).map(|_| ()),
        _ => Err(denied()),
    }
}

pub(crate) fn set_metadata(data: &mut Value, key: &str, value: Value) -> IntegrationResult<()> {
    let object = data.as_object_mut().ok_or(IntegrationError::Invalid)?;
    let meta = object.entry("_meta").or_insert_with(|| json!({}));
    meta.as_object_mut()
        .ok_or(IntegrationError::Invalid)?
        .insert(key.to_owned(), value);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interval() -> Value {
        json!({"startTime":"2027-01-12T10:00:00","endTime":"2027-01-12T10:30:00",
            "timeZone":"Europe/Berlin","durationMinutes":30,"attendeeEmails":["owner@example.test"]})
    }

    #[test]
    fn calendar_mcp_availability_display_offset() {
        let request = Suggestion::parse(&interval()).unwrap();
        let response = json!({"content":[],"isError":false,"structuredContent":{
            "timeSlots":[{"start":{"dateTime":"2027-01-12T09:00:00Z","timeZone":"Europe/Berlin"},
                          "end":{"dateTime":"2027-01-12T09:30:00Z","timeZone":"Europe/Berlin"}}]
        }});
        let verified = request.result(&response).unwrap();
        assert!(verified.verified_exact());
        assert_eq!(
            verified.projection()["slots"][0]["start"],
            "2027-01-12T10:00:00"
        );
        assert!(
            timed(&json!({"dateTime":"2027-10-31T02:30:00","timeZone":"Europe/Berlin"})).is_err()
        );
        assert!(
            timed(&json!({"dateTime":"2027-03-28T02:30:00","timeZone":"Europe/Berlin"})).is_err()
        );
        assert!(timed(&json!({"date":"2027-01-12"})).is_err());
        assert_eq!(
            request
                .result(&json!({"isError":false,"structuredContent":{}}))
                .unwrap()
                .projection()["status"],
            "no_matching_suggestion"
        );
    }

    #[test]
    fn calendar_mcp_booking_g04_guests_projects_both_guard_checks() {
        let event = json!({"startTime":"2027-01-12T10:00:00","endTime":"2027-01-12T10:30:00",
            "timeZone":"Europe/Berlin","attendees":[{"email":"Ben@EXAMPLE.test"}],
            "summary":"Planning","notificationLevel":"ALL"});
        let booking = Booking::parse(&event).unwrap();
        let owner = GoogleMailboxAddress::parse("owner@example.test").unwrap();
        let expected = booking.guard(owner.clone()).unwrap();
        assert_eq!(
            expected["attendeeEmails"],
            json!(["Ben@example.test", "owner@example.test"])
        );
        let mut guard = CalendarGuard {
            input_schema: json!({"type":"object"}),
            output_schema: json!({"type":"object"}),
            operation_version: uuid::Uuid::new_v4(),
            policy: crate::application::agent::ApprovedActionPolicy {
                capability: crate::domain::workflow::TypeName::parse("mcp.suggest_time").unwrap(),
                policy_revision: 1,
                effect: crate::application::agent::ActionEffect::Read,
                recovery: crate::application::agent::ActionRecovery::Reconcile,
            },
            arguments: super::super::OperationArguments::new(expected.clone()).unwrap(),
            predecessor_receipt: crate::domain::integrations::AppPolicyDigest::parse(
                "a".repeat(64),
            )
            .unwrap(),
        };
        assert!(guard.validate(&event, owner.clone()).is_ok());
        for (field, invalid) in [
            ("attendeeEmails", json!(["owner@example.test"])),
            (
                "attendeeEmails",
                json!([
                    "Ben@example.test",
                    "other@example.test",
                    "owner@example.test"
                ]),
            ),
            (
                "attendeeEmails",
                json!(["ben@example.test", "owner@example.test"]),
            ),
            (
                "attendeeEmails",
                json!(["Ben@example.test", "other@example.test"]),
            ),
            ("timeZone", json!("Etc/UTC")),
            ("startTime", json!("2027-01-12T10:01:00")),
            ("durationMinutes", json!(31)),
        ] {
            let mut altered = expected.clone();
            altered[field] = invalid;
            guard.arguments = super::super::OperationArguments::new(altered).unwrap();
            assert!(guard.validate(&event, owner.clone()).is_err(), "{field}");
        }
    }
}
