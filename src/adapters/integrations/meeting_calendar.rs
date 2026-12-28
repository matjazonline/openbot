use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use url::Url;

use crate::{
    app_error::AppResult,
    application::meetings::calendar_sync::{
        CalendarPage, CalendarProvider, CalendarRule, CalendarWindow, Occurrence, PAGE_SIZE,
        bounded_identifier, calendar_unavailable,
    },
    entities::meeting::MeetingJoinUrl,
};

const GOOGLE_FIELDS: &str = "id,status,visibility,eventType,start,recurringEventId,originalStartTime,organizer(self),attendees(self,responseStatus),conferenceData(entryPoints(entryPointType,uri)),hangoutLink,summary";
const GRAPH_FIELDS: &str = "id,type,seriesMasterId,originalStart,start,subject,sensitivity,isDraft,isCancelled,isAllDay,isOrganizer,responseStatus,onlineMeeting";

pub(crate) const LIST_OPERATION: &str = "meeting.calendar.list";
pub(crate) const GET_OPERATION: &str = "meeting.calendar.get";
pub(crate) const PRIMARY_ID_OPERATION: &str = "meeting.calendar.primary_id";

pub(crate) fn primary_id_request(provider: CalendarProvider) -> Value {
    let path = match provider {
        CalendarProvider::GoogleCalendar => "/calendar/v3/calendars/primary?fields=id",
        CalendarProvider::MicrosoftOutlook => "/v1.0/me/calendar?$select=id",
    };
    json!({"method":"GET","path":path})
}

pub(crate) fn primary_id(data: &Value) -> AppResult<&str> {
    let bytes = data["body_bytes"]
        .as_u64()
        .ok_or_else(calendar_unavailable)?;
    let id = data["body"]["id"]
        .as_str()
        .ok_or_else(calendar_unavailable)?;
    (bytes <= 8192 && bounded_identifier(id) && id != "primary")
        .then_some(id)
        .ok_or_else(calendar_unavailable)
}

pub(crate) const BINDING_PREFIX: &str = "meeting-calendar/";

fn endpoint(rule: &CalendarRule, event: Option<&str>) -> AppResult<Url> {
    if !bounded_identifier(&rule.calendar_id) || event.is_some_and(|id| !bounded_identifier(id)) {
        return Err(calendar_unavailable());
    }
    let mut url = Url::parse(rule.provider.origin()).map_err(|_| calendar_unavailable())?;
    {
        let mut path = url
            .path_segments_mut()
            .map_err(|_| calendar_unavailable())?;
        path.clear();
        match rule.provider {
            CalendarProvider::GoogleCalendar => {
                path.extend(["calendar", "v3", "calendars", &rule.calendar_id, "events"]);
                if let Some(event) = event {
                    path.push(event);
                }
            }
            CalendarProvider::MicrosoftOutlook => {
                path.extend(["v1.0", "me"]);
                if rule.calendar_id == "primary" {
                    path.push("calendar");
                } else {
                    path.extend(["calendars", &rule.calendar_id]);
                }
                if let Some(event) = event {
                    path.extend(["events", event]);
                } else {
                    path.push("calendarView");
                }
            }
        };
    }
    Ok(url)
}

pub(crate) fn list_request(
    rule: &CalendarRule,
    window: CalendarWindow,
    cursor: Option<&SecretString>,
) -> AppResult<Value> {
    let mut url = endpoint(rule, None)?;
    let start = window.start.to_rfc3339();
    let end = window.end.to_rfc3339();
    let size = PAGE_SIZE.to_string();
    match rule.provider {
        CalendarProvider::GoogleCalendar => {
            url.query_pairs_mut().extend_pairs([
                ("timeMin", start.as_str()),
                ("timeMax", end.as_str()),
                ("maxResults", size.as_str()),
                ("singleEvents", "true"),
                ("showDeleted", "true"),
                ("fields", &format!("nextPageToken,items({GOOGLE_FIELDS})")),
            ]);
            if let Some(cursor) = cursor {
                let value = cursor.expose_secret();
                if value.is_empty() || value.len() > 1024 || value.chars().any(char::is_control) {
                    return Err(calendar_unavailable());
                }
                url.query_pairs_mut().append_pair("pageToken", value);
            }
        }
        CalendarProvider::MicrosoftOutlook => {
            url.query_pairs_mut().extend_pairs([
                ("startDateTime", start.as_str()),
                ("endDateTime", end.as_str()),
                ("$top", size.as_str()),
                ("$select", GRAPH_FIELDS),
            ]);
            if let Some(cursor) = cursor {
                use std::collections::BTreeMap;
                let next =
                    Url::parse(cursor.expose_secret()).map_err(|_| calendar_unavailable())?;
                if next.origin() != url.origin()
                    || next.path() != url.path()
                    || !next.username().is_empty()
                    || next.password().is_some()
                    || next.fragment().is_some()
                {
                    return Err(calendar_unavailable());
                }
                let mut candidate = BTreeMap::new();
                for (key, value) in next.query_pairs() {
                    if candidate
                        .insert(key.into_owned(), value.into_owned())
                        .is_some()
                    {
                        return Err(calendar_unavailable());
                    }
                }
                if candidate
                    .remove("$skiptoken")
                    .is_none_or(|value| value.is_empty())
                    || candidate
                        != url
                            .query_pairs()
                            .map(|(key, value)| (key.into_owned(), value.into_owned()))
                            .collect()
                {
                    return Err(calendar_unavailable());
                }
                url.set_query(next.query());
            }
        }
    }
    wire(&url)
}

pub(crate) fn get_request(rule: &CalendarRule, event: &str) -> AppResult<Value> {
    let mut url = endpoint(rule, Some(event))?;
    url.query_pairs_mut().append_pair(
        match rule.provider {
            CalendarProvider::GoogleCalendar => "fields",
            CalendarProvider::MicrosoftOutlook => "$select",
        },
        match rule.provider {
            CalendarProvider::GoogleCalendar => GOOGLE_FIELDS,
            CalendarProvider::MicrosoftOutlook => GRAPH_FIELDS,
        },
    );
    wire(&url)
}

fn wire(url: &Url) -> AppResult<Value> {
    let path = &url[url::Position::BeforePath..];
    if path.len() > 2048 || path.contains("://") {
        return Err(calendar_unavailable());
    }
    Ok(json!({"method":"GET","path":path}))
}

pub(crate) fn normalized_page(
    rule: &CalendarRule,
    value: &Value,
    body_bytes: usize,
) -> AppResult<CalendarPage> {
    if body_bytes == 0
        || body_bytes > crate::application::transport::MAX_INBOUND_EVENT_PAYLOAD_BYTES
    {
        return Err(calendar_unavailable());
    }
    let (events, next) = match rule.provider {
        CalendarProvider::GoogleCalendar => (&value["items"], &value["nextPageToken"]),
        CalendarProvider::MicrosoftOutlook => (&value["value"], &value["@odata.nextLink"]),
    };
    let items = events.as_array().ok_or_else(calendar_unavailable)?;
    let mut normalized = Vec::with_capacity(items.len().min(PAGE_SIZE));
    if items.len() > PAGE_SIZE {
        return Err(calendar_unavailable());
    }
    for event in items {
        // Invalid timing, privacy or conference facts can only disqualify an item. A missing
        // identity, in contrast, makes the whole scan unusable as absence evidence.
        normalized.push(normalized_event(rule, event)?);
    }
    let next = if next.is_null() {
        None
    } else {
        Some(SecretString::from(
            next.as_str().ok_or_else(calendar_unavailable)?.to_owned(),
        ))
    };
    Ok(CalendarPage {
        events: normalized,
        next,
        body_bytes,
    })
}

pub(crate) fn normalized_event(rule: &CalendarRule, value: &Value) -> AppResult<Occurrence> {
    let event_id = id(&value["id"])?;
    match rule.provider {
        CalendarProvider::GoogleCalendar => google(rule, value, event_id),
        CalendarProvider::MicrosoftOutlook => graph(rule, value, event_id),
    }
}

fn id(value: &Value) -> AppResult<String> {
    Ok(value
        .as_str()
        .filter(|value| bounded_identifier(value))
        .ok_or_else(calendar_unavailable)?
        .to_owned())
}

fn opaque_time(value: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|date| date.with_timezone(&Utc))
}

fn local_time(value: &Value) -> Option<DateTime<Utc>> {
    opaque_time(&value["dateTime"]).or_else(|| {
        let time =
            NaiveDateTime::parse_from_str(value["dateTime"].as_str()?, "%Y-%m-%dT%H:%M:%S%.f")
                .ok()?;
        let zone: chrono_tz::Tz = value["timeZone"].as_str()?.parse().ok()?;
        zone.from_local_datetime(&time)
            .single()
            .map(|time| time.with_timezone(&Utc))
    })
}

fn scheduled_time(value: &Value) -> Option<DateTime<Utc>> {
    // PostgreSQL keeps microseconds. Feed timestamps and prejoin reads must compare at that precision.
    DateTime::from_timestamp_micros(local_time(value)?.timestamp_micros())
}

fn key(event: &str, series: Option<&str>, original: Option<DateTime<Utc>>) -> AppResult<String> {
    match (series, original) {
        (Some(series), Some(original)) => Ok(format!(
            "series:{}:{series}:{}",
            series.len(),
            original.to_rfc3339()
        )),
        (None, None) => Ok(format!("event:{event}")),
        _ => Err(calendar_unavailable()),
    }
}

fn title(value: &Value) -> Option<String> {
    Some(
        value
            .as_str()?
            .chars()
            .filter(|ch| !ch.is_control())
            .take(512)
            .collect(),
    )
}

fn google(rule: &CalendarRule, value: &Value, event_id: String) -> AppResult<Occurrence> {
    let series = value.get("recurringEventId").map(id).transpose()?;
    let original = &value["originalStartTime"];
    let key = match (series.as_deref(), original["date"].as_str()) {
        (Some(series), Some(day)) if original["dateTime"].is_null() => {
            let day = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
                .map_err(|_| calendar_unavailable())?;
            format!("day-series:{}:{series}:{day}", series.len())
        }
        (series, _) => key(&event_id, series, local_time(original))?,
    };
    let start = scheduled_time(&value["start"]);
    let cancelled = value["status"].as_str() == Some("cancelled");
    let declined = value["attendees"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|entry| {
            entry["self"].as_bool() == Some(true)
                && entry["responseStatus"].as_str() == Some("declined")
        });
    let disqualified = declined
        || start.is_none()
        || matches!(
            value["visibility"].as_str(),
            Some("private" | "confidential")
        )
        || !matches!(value["status"].as_str(), Some("confirmed" | "tentative"))
        || !matches!(value["eventType"].as_str(), None | Some("default"));
    let mut links = value["conferenceData"]["entryPoints"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["entryPointType"].as_str() == Some("video"))
        .filter_map(|entry| entry["uri"].as_str())
        .collect::<Vec<_>>();
    links.extend(value["hangoutLink"].as_str());
    links.sort_unstable();
    links.dedup();
    let link = match links.as_slice() {
        [only] => MeetingJoinUrl::parse(only).ok(),
        _ => None,
    };
    Ok(Occurrence {
        key,
        event_id,
        series_id: series,
        start,
        title: title(&value["summary"]),
        link,
        cancelled,
        disqualified,
        owned: rule.calendar_id == "primary" && value["organizer"]["self"].as_bool() == Some(true),
    })
}

fn graph(rule: &CalendarRule, value: &Value, event_id: String) -> AppResult<Occurrence> {
    let series = match value["type"].as_str() {
        Some("occurrence" | "exception") => Some(id(&value["seriesMasterId"])?),
        Some("singleInstance") => None,
        _ => return Err(calendar_unavailable()),
    };
    let key = key(
        &event_id,
        series.as_deref(),
        opaque_time(&value["originalStart"]),
    )?;
    let start = scheduled_time(&value["start"]);
    let cancelled = value["isCancelled"].as_bool() == Some(true);
    let response = value["responseStatus"]["response"].as_str();
    let disqualified = value["isCancelled"].as_bool().is_none()
        || value["isAllDay"].as_bool() != Some(false)
        || value["isDraft"].as_bool() != Some(false)
        || value["sensitivity"].as_str() != Some("normal")
        || start.is_none()
        || response.is_none_or(|status| status.eq_ignore_ascii_case("declined"));
    let link = value["onlineMeeting"]["joinUrl"]
        .as_str()
        .and_then(|url| MeetingJoinUrl::parse(url).ok());
    Ok(Occurrence {
        key,
        event_id,
        series_id: series,
        start,
        title: title(&value["subject"]),
        link,
        cancelled,
        disqualified,
        owned: rule.calendar_id == "primary" && value["isOrganizer"].as_bool() == Some(true),
    })
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use crate::{
        application::meetings::calendar_sync::{CalendarSelection, JoinMode, SelectionKind},
        application::meetings::dispatch::MeetingActor,
        domain::workflow::CompanyId,
    };

    use super::*;

    fn rule(provider: CalendarProvider) -> CalendarRule {
        CalendarRule {
            id: Uuid::new_v4(),
            actor: MeetingActor {
                company: CompanyId::new(Uuid::new_v4()),
                user: Uuid::new_v4(),
            },
            provider,
            account_id: Uuid::new_v4(),
            grant_id: Uuid::new_v4(),
            account_authorization: 1,
            grant_revision: 1,
            revision: 1,
            calendar_id: "primary".into(),
            mode: JoinMode::SelectedEventsOnly,
            title_prefix: None,
            selections: vec![CalendarSelection {
                kind: SelectionKind::Series,
                key: "series-a".into(),
            }],
        }
    }

    #[test]
    fn meeting_calendar_sync_preserves_recurring_identity_when_dst_changes_current_start() {
        for provider in [
            CalendarProvider::GoogleCalendar,
            CalendarProvider::MicrosoftOutlook,
        ] {
            let rule = rule(provider);
            let mut raw = match provider {
                CalendarProvider::GoogleCalendar => json!({
                    "id":"a","recurringEventId":"series-a","status":"confirmed","visibility":"default",
                    "originalStartTime":{"dateTime":"2026-03-06T09:00:00","timeZone":"America/New_York"},
                    "start":{"dateTime":"2026-03-06T09:00:00","timeZone":"America/New_York"},
                    "hangoutLink":"https://meet.google.com/abc-defg-hij",
                }),
                CalendarProvider::MicrosoftOutlook => json!({
                    "id":"a","seriesMasterId":"series-a","type":"exception","originalStart":"2026-03-06T14:00:00Z",
                    "start":{"dateTime":"2026-03-06T14:00:00.0000000","timeZone":"UTC"},
                    "isCancelled":false,"isDraft":false,"isAllDay":false,"sensitivity":"normal",
                    "responseStatus":{"response":"accepted"},"isOrganizer":true,
                    "onlineMeeting":{"joinUrl":"https://meet.google.com/abc-defg-hij"},
                }),
            };
            let old = normalized_event(&rule, &raw).unwrap();
            raw["id"] = json!("b");
            raw["start"] = match provider {
                CalendarProvider::GoogleCalendar => {
                    json!({"dateTime":"2026-03-09T09:00:00","timeZone":"America/New_York"})
                }
                CalendarProvider::MicrosoftOutlook => {
                    json!({"dateTime":"2026-03-09T13:00:00.0000000","timeZone":"UTC"})
                }
            };
            let revised = normalized_event(&rule, &raw).unwrap();
            assert!(rule.selects(&old) && rule.selects(&revised));
            assert_eq!(old.key, revised.key);
            assert_ne!(old.event_id, revised.event_id);
            assert_eq!(
                revised.start.unwrap().to_rfc3339(),
                "2026-03-09T13:00:00+00:00"
            );
            let mut excluding = rule.clone();
            excluding.selections.push(CalendarSelection {
                kind: SelectionKind::ExcludeOccurrence,
                key: revised.key,
            });
            assert!(!excluding.selects(&normalized_event(&excluding, &raw).unwrap()));
        }
    }

    #[test]
    fn meeting_calendar_sync_owned_match_requires_authenticated_primary_mailbox() {
        let mut rule = rule(CalendarProvider::MicrosoftOutlook);
        rule.mode = JoinMode::AllOwnedMeetingsWithLink;
        let event = json!({
            "id":"a","type":"singleInstance",
            "start":{"dateTime":"2026-03-06T14:00:00.0000000","timeZone":"UTC"},
            "isCancelled":false,"isDraft":false,"isAllDay":false,"sensitivity":"normal",
            "responseStatus":{"response":"accepted"},"isOrganizer":true,
            "onlineMeeting":{"joinUrl":"https://meet.google.com/abc-defg-hij"},
        });
        assert!(rule.selects(&normalized_event(&rule, &event).unwrap()));
        rule.calendar_id = "named-shared-calendar".into();
        assert!(!rule.selects(&normalized_event(&rule, &event).unwrap()));
    }

    #[test]
    fn meeting_calendar_sync_refuses_foreign_and_mismatched_graph_page_lineage() {
        let rule = rule(CalendarProvider::MicrosoftOutlook);
        let start = DateTime::parse_from_rfc3339("2026-12-27T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let window = CalendarWindow {
            start,
            end: start + chrono::Duration::days(1),
        };
        let request = list_request(&rule, window, None).unwrap();
        let mut next = endpoint(&rule, None).unwrap();
        next.query_pairs_mut().extend_pairs([
            ("startDateTime", "2026-12-27T00:00:00+00:00"),
            ("endDateTime", "2026-12-28T00:00:00+00:00"),
            ("$top", "100"),
            ("$select", GRAPH_FIELDS),
            ("$skiptoken", "opaque-page"),
        ]);
        assert!(request.is_object());
        assert!(list_request(&rule, window, Some(&SecretString::from(next.to_string()))).is_ok());
        let mut foreign = next.clone();
        foreign.set_host(Some("other.example.test")).unwrap();
        assert!(
            list_request(
                &rule,
                window,
                Some(&SecretString::from(foreign.to_string()))
            )
            .is_err()
        );
        let later = CalendarWindow {
            start: window.start + chrono::Duration::hours(1),
            end: window.end,
        };
        assert!(list_request(&rule, later, Some(&SecretString::from(next.to_string()))).is_err());
    }
}
