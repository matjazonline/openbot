use super::*;

fn state(
    turn_state: &str,
    reason: Option<&str>,
    run_state: Option<&str>,
    waiting_reason: Option<&str>,
    question: bool,
) -> Result<RoomTurnState, &'static str> {
    RoomTurnState::from_facts(RoomTurnFacts {
        turn_state,
        reason,
        run_state,
        waiting_reason,
        question,
    })
}

/// Every row of the D1.4 mapping table, and the combinations the schema does not admit.
#[test]
fn room_turn_state_mapping() {
    use RoomTurnState::*;
    for (turn, reason, run, waiting, question, expected) in [
        ("queued", None, None, None, false, Queued),
        ("active", None, Some("queued"), None, false, Queued),
        ("active", None, Some("running"), None, false, Working),
        (
            "active",
            None,
            Some("waiting"),
            Some("decision"),
            false,
            AwaitingReview,
        ),
        (
            "active",
            None,
            Some("waiting"),
            Some("event"),
            true,
            WaitingForInput,
        ),
        (
            "active",
            None,
            Some("waiting"),
            Some("reconciliation"),
            false,
            NeedsAttention,
        ),
        (
            "active",
            None,
            Some("waiting"),
            Some("event"),
            false,
            Waiting,
        ),
        (
            "active",
            None,
            Some("waiting"),
            Some("timer"),
            false,
            Waiting,
        ),
        (
            "active",
            None,
            Some("waiting"),
            Some("child_run"),
            false,
            Waiting,
        ),
        (
            "active",
            None,
            Some("waiting"),
            Some("effect"),
            false,
            Waiting,
        ),
        (
            "active",
            None,
            Some("waiting"),
            Some("agent_turn"),
            false,
            Waiting,
        ),
        // A question row only refines an event wait.
        (
            "active",
            None,
            Some("waiting"),
            Some("timer"),
            true,
            Waiting,
        ),
        ("active", None, Some("succeeded"), None, false, Replying),
        ("active", None, Some("failed"), None, false, Failed),
        ("active", None, Some("cancelled"), None, false, Cancelling),
        ("cancelling", None, Some("running"), None, false, Cancelling),
        (
            "completed",
            Some("room.replied"),
            None,
            None,
            false,
            Replied,
        ),
        (
            "completed",
            Some("room.no_reply"),
            None,
            None,
            false,
            NoReply,
        ),
        (
            "completed",
            Some("room.publication_failed"),
            None,
            None,
            false,
            Ended,
        ),
        (
            "refused",
            Some("room.unavailable"),
            None,
            None,
            false,
            Refused,
        ),
        ("failed", Some("room.run_failed"), None, None, false, Failed),
        (
            "cancelled",
            Some("room.paused"),
            None,
            None,
            false,
            Cancelled,
        ),
    ] {
        assert_eq!(
            state(turn, reason, run, waiting, question),
            Ok(expected),
            "{turn} {reason:?} {run:?} {waiting:?} {question}"
        );
    }
    assert!(state("active", None, None, None, false).is_err());
    assert!(state("active", None, Some("bogus"), None, false).is_err());
    assert!(state("bogus", None, None, None, false).is_err());
}

fn view(state: RoomTurnState, reason: Option<&str>) -> RoomTurnView {
    RoomTurnView {
        member_label: "Agent".into(),
        state,
        reason: reason.map(str::to_owned),
        review: None,
        respondent_label: Some("Dana".into()),
        history_omitted: false,
    }
}

/// A code with no row is shown by state, and "Ended" only for a completed turn.
#[test]
fn room_turn_reason_fallback_is_by_state() {
    assert_eq!(
        view(RoomTurnState::Refused, Some("budget.unit_exhausted")).text(),
        "The department's budget is used up"
    );
    assert_eq!(
        view(RoomTurnState::Refused, Some("new.code")).text(),
        "Refused (new.code)"
    );
    assert_eq!(
        view(RoomTurnState::Failed, Some("new.code")).text(),
        "Failed (new.code)"
    );
    assert_eq!(
        view(RoomTurnState::Cancelled, Some("new.code")).text(),
        "Cancelled (new.code)"
    );
    assert_eq!(
        view(RoomTurnState::Ended, Some("new.code")).text(),
        "Ended (new.code)"
    );
    assert_eq!(discussion_reason_words("new.code"), "Stopped (new.code)");
    assert_eq!(
        discussion_reason_words("room.deadline"),
        "The discussion reached its deadline"
    );
    assert_eq!(
        view(RoomTurnState::Replied, Some("room.replied")).text(),
        "Replied"
    );
    assert_eq!(
        view(RoomTurnState::WaitingForInput, None).text(),
        "Waiting for an answer from Dana"
    );
    // An active turn whose run failed has no reason yet: the state's own words.
    assert_eq!(view(RoomTurnState::Failed, None).text(), "Run failed");
    for kind in RoleRefusalKind::ALL {
        assert_eq!(
            room_reason_text(kind.code()),
            Some("A role the agent's workflow needs could not be filled")
        );
    }
}

#[test]
fn room_turn_review_link_is_only_on_a_readable_message() {
    let mut turn = view(RoomTurnState::AwaitingReview, None);
    turn.review = Some(Uuid::new_v4());
    let entry = RoomEntryView {
        reply_to: None,
        addressees: Vec::new(),
        turns: vec![turn.clone()],
    };
    assert_eq!(entry.clone().for_reader(true).turns[0].review, turn.review);
    let restricted = entry.for_reader(false);
    assert_eq!(restricted.turns[0].review, None);
    // The state and who it is are kept: roster facts every room reader may see.
    assert_eq!(restricted.turns[0].state, RoomTurnState::AwaitingReview);
    assert_eq!(restricted.turns[0].member_label, turn.member_label);
}

/// 09R-P05-B1-R1-S1 item 5: a dropped mention is named, with why it was dropped.
#[test]
fn room_dropped_mention_names_the_mention_and_the_reason() {
    use crate::entities::room_timeline::RoomDroppedMention;
    let left = RoomDroppedMention {
        text: Some("@helper".into()),
        left_room: true,
    };
    assert_eq!(
        left.sentence(),
        "@helper is no longer in the room, so it was dropped."
    );
    let moved = RoomDroppedMention {
        text: Some("@hel".into()),
        left_room: false,
    };
    assert_eq!(
        moved.sentence(),
        "@hel no longer matches the member it named, so it was dropped."
    );
    let unknown = RoomDroppedMention {
        text: None,
        left_room: false,
    };
    assert!(
        unknown
            .sentence()
            .starts_with("A mention no longer matches")
    );
}
