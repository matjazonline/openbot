use super::*;
use chrono::TimeZone;

#[test]
fn department_workspace_window_cutoffs_are_utc_midnight_and_rolling_days() {
    let now = Utc.with_ymd_and_hms(2026, 11, 22, 0, 0, 0).unwrap();
    assert_eq!(
        CompletionWindow::Today.cutoff(now),
        now,
        "exactly midnight is today's start"
    );
    let late = Utc.with_ymd_and_hms(2026, 11, 22, 23, 59, 59).unwrap();
    assert_eq!(CompletionWindow::Today.cutoff(late), now);
    assert_eq!(
        CompletionWindow::Week.cutoff(late),
        late - Duration::days(7)
    );
    assert_eq!(
        CompletionWindow::Month.cutoff(late),
        late - Duration::days(30)
    );
}

#[test]
fn department_workspace_request_values_accept_only_known_choices() {
    for (value, window) in [
        ("today", CompletionWindow::Today),
        ("week", CompletionWindow::Week),
        ("month", CompletionWindow::Month),
    ] {
        assert_eq!(CompletionWindow::parse(value).unwrap(), window);
        assert_eq!(window.as_str(), value);
    }
    for bad in ["", "Today", "year", "today "] {
        assert!(CompletionWindow::parse(bad).is_err(), "{bad:?}");
    }
    assert!(DepartmentTab::parse("settings").is_err());
    assert!(WorkFilter::parse("attention").is_ok());
    assert!(DepartmentSort::parse("attention").is_ok());
}

#[test]
fn department_workspace_cursors_are_scoped_bounded_and_not_forgeable_into_other_lists() {
    let scope = "a".repeat(64);
    let token = WorkspaceCursor::encode(&scope, CursorPosition::Department { id: Uuid::nil() });
    let parsed = WorkspaceCursor::parse(&token).unwrap();
    assert!(parsed.position(&scope).is_ok());
    assert!(
        parsed.position(&"b".repeat(64)).is_err(),
        "another list's scope"
    );
    assert!(WorkspaceCursor::parse("not base64 !").is_err());
    assert!(
        WorkspaceCursor::parse(&"A".repeat(2049)).is_err(),
        "over-long token"
    );
    let short = WorkspaceCursor::encode("short", CursorPosition::Department { id: Uuid::nil() });
    assert!(
        WorkspaceCursor::parse(&short).is_err(),
        "a scope that is not a digest"
    );
    let long_name = WorkspaceCursor::encode(
        &scope,
        CursorPosition::Roster(RosterPosition {
            own: false,
            name: "x".repeat(1025),
            id: Uuid::nil(),
        }),
    );
    assert!(WorkspaceCursor::parse(&long_name).is_err());
    assert!(PageInput::new(None, 0).is_err());
    assert!(PageInput::new(None, PageInput::MAX_LIMIT + 1).is_err());
    assert_eq!(PageInput::default().limit(), PageInput::DEFAULT_LIMIT);
}
