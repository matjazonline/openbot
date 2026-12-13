use super::*;
use crate::application::thread_activity::{ThreadRunActivity, ThreadRuns};

#[test]
fn conversations_identify_each_run_and_its_own_reply() {
    let company = mailbox_company();
    let channel = mailbox_channel(company.id);
    let thread = mailbox_thread(channel.id);
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let mut runs = ThreadRuns {
        inspectable: Default::default(),
        items: vec![
            ThreadRunActivity {
                run_id: first,
                title: "<img src=x onerror=alert(1)>".into(),
                activity: ThreadActivity::Working,
            },
            ThreadRunActivity {
                run_id: second,
                title: "Review".into(),
                activity: ThreadActivity::AwaitingReview,
            },
        ],
        has_more: true,
        message_runs: vec![],
        response_outcomes: vec![],
        responses_truncated: false,
    };
    let mut inbound = mailbox_message(thread.id, "Question");
    inbound.run_ids = vec![first, second];
    let mut reply_one = mailbox_message(thread.id, "First answer");
    reply_one.direction = MessageDirection::Outbound;
    reply_one.run_ids = vec![first];
    let mut reply_two = reply_one.clone();
    reply_two.canonical_id = crate::entities::message::CanonicalMessageId::new(Uuid::new_v4());
    reply_two.body = "Second answer".into();
    reply_two.run_ids = vec![second];
    let messages = [inbound, reply_one, reply_two];
    for membership in [
        CompanyMembership::Owner,
        CompanyMembership::Admin,
        CompanyMembership::Member,
    ] {
        runs.inspectable = if membership.administers_company() {
            [first, second].into_iter().collect()
        } else {
            Default::default()
        };
        let html = message_pane(&MessagePane {
            company_id: company.id,
            inbox: &crate::use_cases::thread::ReadableInbox::from(channel.clone()),
            thread: &thread,
            messages: &messages,
            viewer_email: &mailbox_account_email(),
            activity: &runs,
            error: None,
            viewer_membership: membership,
            room: None,
        });
        assert!(html.contains(&format!("data-run-id=\"{first}\"")));
        assert!(html.contains(&format!("data-run-id=\"{second}\"")));
        assert!(html.contains("Agent working") && html.contains("Awaiting review"));
        assert!(html.contains("&lt;img src=x") && !html.contains("<img src=x"));
        assert!(html.contains("Older runs are not shown"));
        assert_eq!(
            html.contains("href=\"/ui/workflow-runs?"),
            membership.administers_company()
        );
        for (index, expected, other) in [(1, first, second), (2, second, first)] {
            let attribution = message_run_attribution(
                &messages[index],
                company.id,
                RunLinkAccess::Authorized(&runs.inspectable),
            );
            assert!(attribution.contains("Written by"));
            assert!(attribution.contains(&expected.to_string()));
            assert!(!attribution.contains(&other.to_string()));
        }
    }
}

#[test]
fn a_visible_reply_does_not_offer_a_link_to_an_inaccessible_producer() {
    let thread = Uuid::new_v4();
    let run = Uuid::new_v4();
    let mut reply = mailbox_message(thread, "Answer from another channel");
    reply.direction = MessageDirection::Outbound;
    reply.run_ids = vec![run];
    let allowed = Default::default();
    let html = message_run_attribution(&reply, Uuid::new_v4(), RunLinkAccess::Authorized(&allowed));
    assert!(html.contains("Written by"));
    assert!(html.contains(&run.to_string()));
    assert!(!html.contains("href="));
}

#[test]
fn response_outcomes_render_under_each_message_toggle_instead_of_the_bottom_strip() {
    use crate::application::workflow::channel_reply::{
        ChannelResponseOutcome, FinalPublicationState, FinalResponseOutcome,
    };
    use crate::application::workflow::reads::RunStateName;
    use crate::domain::workflow::RunId;
    use crate::entities::address::AddressTarget;
    use crate::entities::message::CanonicalMessageId;

    let company = mailbox_company();
    let channel = mailbox_channel(company.id);
    let thread = mailbox_thread(channel.id);
    let run = Uuid::new_v4();

    let inbound = mailbox_message(thread.id, "Question");
    let mut reply = mailbox_message(thread.id, "Answer");
    reply.canonical_id = CanonicalMessageId::new(Uuid::new_v4());
    reply.direction = MessageDirection::Outbound;
    reply.role = MessageRole::Agent;
    let mut unrelated = mailbox_message(thread.id, "Side note");
    unrelated.canonical_id = CanonicalMessageId::new(Uuid::new_v4());

    let outcome = ChannelResponseOutcome {
        run: RunId::new(run),
        source: inbound.canonical_id,
        target: AddressTarget::Desk(channel.id),
        thread: thread.id,
        execution: RunStateName::Succeeded,
        waiting_for_review: false,
        final_response: Some(FinalResponseOutcome {
            publication: FinalPublicationState::Published,
            message: Some(reply.canonical_id),
            delivery: None,
        }),
        prompt: None,
    };
    let runs = ThreadRuns {
        inspectable: [run].into_iter().collect(),
        items: vec![],
        has_more: false,
        message_runs: vec![],
        response_outcomes: vec![outcome],
        responses_truncated: false,
    };

    // With no active/failed runs, the bottom strip stays empty — no bottom response stack.
    assert!(
        thread_activity_strip(
            &runs,
            company.id,
            RunLinkAccess::Authorized(&runs.inspectable)
        )
        .is_empty()
    );

    let messages = [inbound.clone(), reply.clone(), unrelated.clone()];
    let html = message_pane(&MessagePane {
        company_id: company.id,
        inbox: &crate::use_cases::thread::ReadableInbox::from(channel),
        thread: &thread,
        messages: &messages,
        viewer_email: &mailbox_account_email(),
        activity: &runs,
        error: None,
        viewer_membership: CompanyMembership::Owner,
        room: None,
    });

    assert!(!html.contains(r#"aria-label="Conversation responses""#));
    for id in [inbound.canonical_id.as_uuid(), reply.canonical_id.as_uuid()] {
        assert!(html.contains(&format!(
            r#"data-action="toggle-element" data-target="message-response-panel-{id}""#
        )));
        assert!(html.contains(&format!(
            r#"id="message-response-panel-{id}" class="hidden "#
        )));
    }
    assert!(html.contains("Completed; reply posted"));
    assert!(html.contains(&format!(r#"data-response-run="{run}""#)));
    // An unrelated message has an empty toggle slot (no button) until an outcome arrives.
    assert!(html.contains(&format!(
        r#"<span id="message-response-toggle-{}"></span>"#,
        unrelated.canonical_id.as_uuid()
    )));

    // SSE OOB updates target the same per-message toggle and detail panel slots.
    let oob = thread_response_outcome_updates(
        &runs,
        company.id,
        RunLinkAccess::Authorized(&runs.inspectable),
    );
    for id in [inbound.canonical_id.as_uuid(), reply.canonical_id.as_uuid()] {
        assert!(oob.contains(&format!(
            r#"<span id="message-response-toggle-{id}" hx-swap-oob="innerHTML">"#
        )));
        assert!(oob.contains(&format!(
            r#"<div id="message-response-panel-{id}" hx-swap-oob="innerHTML">"#
        )));
    }
    assert!(oob.contains("Completed; reply posted"));
}
