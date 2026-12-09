//! Finding 03 #13 and #5: how a watcher's query template renders times and places placeholders
//! in a raw request's URL.

use chrono::TimeZone;
use serde_json::json;

use super::*;

fn context(watermark: Option<DateTime<Utc>>, cursor: Option<&str>) -> WatchTemplateContext<'_> {
    WatchTemplateContext {
        // 2026-12-09 09:00:00.123456 UTC, which is 04:00 in New York.
        now_utc: Utc.with_ymd_and_hms(2026, 12, 9, 9, 0, 0).unwrap()
            + chrono::Duration::microseconds(123_456),
        timezone: ScheduleTimezone::from_str("America/New_York").unwrap(),
        source_watermark: watermark,
        cursor,
    }
}

#[test]
fn timestamps_are_utc_seconds_with_z_and_the_watermark_is_the_last_recorded_poll() {
    let watermark = Utc.with_ymd_and_hms(2026, 12, 8, 21, 30, 5).unwrap();
    let template = json!({
        "now": "{{now_iso}}",
        "since": "{{last_checked_iso}}",
        "day": "{{today}}"
    });
    let resolved = resolve_query_template(&template, &context(Some(watermark), None)).unwrap();
    assert_eq!(resolved["now"], "2026-12-09T09:00:00Z");
    assert_eq!(resolved["since"], "2026-12-08T21:30:05Z");
    // `{{today}}` keeps the watcher's timezone.
    assert_eq!(resolved["day"], "2026-12-09");

    // Before any recorded poll the watermark is now.
    let first = resolve_query_template(&template, &context(None, None)).unwrap();
    assert_eq!(first["since"], "2026-12-09T09:00:00Z");
}

#[test]
fn a_raw_request_path_carries_placeholders_percent_encoded() {
    let watermark = Utc.with_ymd_and_hms(2026, 12, 8, 21, 30, 5).unwrap();
    let template = json!({
        "method": "GET",
        "path": "/items?since={{last_checked_iso}}&after={{cursor}}",
        "headers": {"x-cursor": "{{cursor}}"}
    });
    let resolved =
        resolve_watch_query(&template, &context(Some(watermark), Some("a+b/c=="))).unwrap();
    assert_eq!(
        resolved.raw_request["path"],
        "/items?since=2026-12-08T21%3A30%3A05Z&after=a%2Bb%2Fc%3D%3D"
    );
    // Only the path is a URL; other fields keep the value as is.
    assert_eq!(resolved.raw_request["headers"]["x-cursor"], "a+b/c==");
    // Structured values are substituted raw, for consumers that encode them.
    assert_eq!(
        resolved.values["path"],
        "/items?since=2026-12-08T21:30:05Z&after=a+b/c=="
    );
}

#[test]
fn only_a_whole_cursor_path_stays_as_written() {
    let next_page = json!({"method": "GET", "path": "{{cursor}}"});
    let resolved =
        resolve_watch_query(&next_page, &context(None, Some("/items?page=2&per=50"))).unwrap();
    assert_eq!(resolved.raw_request["path"], "/items?page=2&per=50");

    // Any other placeholder making up the whole path is encoded like an embedded one.
    let whole_time = json!({"method": "GET", "path": "{{now_iso}}"});
    let resolved = resolve_watch_query(&whole_time, &context(None, None)).unwrap();
    assert_eq!(resolved.raw_request["path"], "2026-12-09T09%3A00%3A00Z");
}
