//! `room_ui_`: room thread markup rendered by the real handlers over rows the production engine
//! produced (09R-P05-D1 r4 D1.3–D1.4, F2): every turn state from a real run, the timeline's authors,
//! reply linkage and addressees, the discussions panel, the pause banner and the history note.
use super::*;
use crate::application::ports::channel::RoomRosterChange;
use crate::services::test_support::{ScriptedExchange, ScriptedResponse, scripted_scenario};

/// A held scripted answer: `arrival` fires when the model is asked, `release` lets it answer.
pub(super) fn held(
    turn: LlmTurn,
) -> (
    ScriptedExchange,
    tokio::sync::oneshot::Receiver<()>,
    tokio::sync::oneshot::Sender<()>,
) {
    let (arrived, arrival) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel();
    let mut response = ScriptedResponse::json_body(turn.into_body(0));
    response.barrier = Some((arrived, released));
    (
        ScriptedExchange::new(|_| Ok(()), response),
        arrival,
        release,
    )
}

pub(super) async fn label_of(d: &Deployment, principal: Uuid) -> String {
    sqlx::query_scalar("SELECT display_label FROM principals WHERE company_id = $1 AND id = $2")
        .bind(d.fixture.target.company.as_uuid())
        .bind(principal)
        .fetch_one(d.p().pool())
        .await
        .unwrap()
}

pub(super) async fn turn_state(d: &Deployment, thread: Uuid) -> (String, Option<String>) {
    sqlx::query_as(
        "SELECT state, reason FROM room_turns WHERE company_id = $1 AND thread_id = $2 \
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// A room-ready workflow whose only step finishes without a reply.
fn silent_source() -> (
    Value,
    crate::application::workflow::channel_reply::ChannelReplyContract,
) {
    let example =
        crate::application::workflow::channel_reply::examples::response_examples().remove(0);
    let mut source = example.source;
    source["steps"]["start"]["type"] = json!("channel.no_reply");
    source["steps"]["start"]["with"]["value"] = json!({"literal": {"body": ""}});
    room_ready_output(&mut source, "start");
    (source, example.contract)
}

#[tokio::test]
async fn room_ui_turn_states_from_engine_runs_and_the_timeline_linkage() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    // A worker whose model call is held, then answers; an asker that parks on a question; a
    // quiet agent that finishes without a reply.
    let (exchange, arrival, release) = held(LlmTurn::text(
        json!({"body": "Here is the answer"}).to_string(),
    ));
    let worker_llm = scripted_scenario(vec![exchange]).await;
    Box::pin(scripted_agent(&d, "worker", &worker_llm.base_url)).await;
    let idle = scripted_scenario(vec![]).await;
    Box::pin(scripted_agent(&d, "asker", &idle.base_url)).await;
    Box::pin(ask_back_workflow(&d, "asker", true)).await;
    Box::pin(scripted_agent(&d, "hush", &idle.base_url)).await;
    let (source, contract) = silent_source();
    Box::pin(own_workflow_with(
        &d,
        "hush",
        source,
        contract,
        BTreeMap::new(),
        None,
    ))
    .await;
    let (worker, asker, quiet, owner) = (
        agent_principal(&d, "worker").await,
        agent_principal(&d, "asker").await,
        agent_principal(&d, "hush").await,
        owner_principal(&d).await,
    );
    let member = site.principal(&d, site.member).await;
    let room = open_room(&d, "states", &[owner, member, worker, asker, quiet]).await;

    // Working while the model call is held, then Replied.
    let (worked, asked) = ask(
        &d,
        room,
        &[(worker, handle_of(&d, worker).await)],
        "please work",
    )
    .await;

    let seen_working = std::sync::atomic::AtomicBool::new(false);
    let race = async {
        tokio::time::timeout(Duration::from_secs(20), arrival)
            .await
            .expect("the model was asked")
            .expect("barrier");
        let pane = thread_pane(&site, site.owner, room, worked).await;
        let chips = turns_of(&pane, asked);
        assert!(chips.contains(r#"data-turn-state="working""#), "{chips}");
        assert!(chips.contains("Agent working…"), "{chips}");
        seen_working.store(true, std::sync::atomic::Ordering::SeqCst);
        release.send(()).expect("release the answer");
    };
    let replied = d.run_until("the worker replied", async || {
        seen_working.load(std::sync::atomic::Ordering::SeqCst)
            && turn_state(&d, worked).await.0 == "completed"
    });
    Box::pin(async { tokio::join!(replied, race) }).await;
    let pane = thread_pane(&site, site.member, room, worked).await;
    let chips = turns_of(&pane, asked);
    assert!(chips.contains(r#"data-turn-state="replied""#), "{chips}");
    assert!(
        chips.contains(&label_of(&d, worker).await),
        "the chip names the member"
    );
    // The request names its addressee and offers the Reply action.
    let request = between(
        &pane,
        &format!(r#"id="room-entry-{asked}""#),
        r#"id="room-turns-"#,
    );
    assert!(
        request.contains(&format!(r#"data-addressee="{worker}""#)),
        "{request}"
    );
    assert!(pane.contains(r#"data-action="room-reply""#));
    // The agent's reply shows the request it answers (09R-P05-B1-R1-F6): display only, so the
    // request's author is not listed as addressed by it.
    let answer: Uuid = sqlx::query_scalar(
        "SELECT message.id FROM messages AS message JOIN thread_messages AS association \
           ON association.company_id = message.company_id AND association.message_id = message.id \
         WHERE message.company_id = $1 AND association.thread_id = $2 \
           AND message.author_principal_id = $3",
    )
    .bind(site.company)
    .bind(worked)
    .bind(worker)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    let reply_entry = between(
        &pane,
        &format!(r#"id="room-entry-{answer}""#),
        r#"id="room-turns-"#,
    );
    assert!(
        reply_entry.contains(&format!(
            r##"Replying to <a class="link" href="#room-entry-{asked}">{}</a>"##,
            label_of(&d, owner).await
        )),
        "{reply_entry}"
    );
    assert!(!reply_entry.contains("data-addressee"), "{reply_entry}");
    let turns: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM room_turns WHERE company_id = $1 AND thread_id = $2",
    )
    .bind(site.company)
    .bind(worked)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(turns, 1, "the answered request wakes nobody");

    // WaitingForInput, naming who is asked.
    let (waiting, question_for) = ask(
        &d,
        room,
        &[(asker, handle_of(&d, asker).await)],
        "please decide",
    )
    .await;
    Box::pin(d.run_until("the asker parked on its question", async || {
        d.count(
            "SELECT count(*) FROM workflow_channel_questions AS question JOIN workflow_waits AS wait \
               ON wait.company_id = question.company_id AND wait.id = question.wait_id \
             WHERE question.company_id = $1 AND wait.state = 'waiting'",
        )
        .await
            == 1
    }))
    .await;
    let pane = thread_pane(&site, site.owner, room, waiting).await;
    let chips = turns_of(&pane, question_for);
    assert!(
        chips.contains(r#"data-turn-state="waiting_for_input""#),
        "{chips}"
    );
    assert!(
        chips.contains(&format!(
            "Waiting for an answer from {}",
            label_of(&d, owner).await
        )),
        "{chips}"
    );

    // NoReply; then the quiet agent leaves the room and the request shows it removed.
    let (silent, quiet_request) = ask(
        &d,
        room,
        &[(quiet, handle_of(&d, quiet).await)],
        "ignore this",
    )
    .await;
    Box::pin(d.run_until("the quiet agent finished", async || {
        turn_state(&d, silent).await.0 == "completed"
    }))
    .await;
    assert_eq!(
        turn_state(&d, silent).await,
        ("completed".into(), Some("room.no_reply".into()))
    );
    ChannelPersistence::change_room_roster(
        d.p(),
        d.fixture.target.actor,
        site.company,
        room,
        RoomRosterChange::Remove(crate::entities::transport::PrincipalId::new(quiet)),
    )
    .await
    .unwrap();
    let pane = thread_pane(&site, site.owner, room, silent).await;
    let chips = turns_of(&pane, quiet_request);
    assert!(chips.contains(r#"data-turn-state="no_reply""#), "{chips}");
    assert!(chips.contains("No reply"));
    let request = between(
        &pane,
        &format!(r#"id="room-entry-{}""#, quiet_request),
        r#"id="room-turns-"#,
    );
    let addressee = between(request, &format!(r#"data-addressee="{quiet}""#), "</span>");
    assert!(addressee.contains("(no longer a member)"), "{addressee}");
    assert_eq!(worker_llm.finish().await.unwrap(), 1);

    // Reply linkage through the reply form (D1.3): the member answers the worker's reply, which
    // is in the window and links to its bubble; the reply addresses the worker "via reply". The
    // engine does not run again, so that addressing starts no model call.
    let reply = published(&d, worked)
        .await
        .pop()
        .expect("the worker's reply");
    let reply_form = format!("/ui/reply?company_id={}&channel_id={room}", site.company);
    let send = async |target: Uuid, text: &'static str| {
        let fields = [
            ("company_id", site.company.to_string()),
            ("channel_id", room.to_string()),
            ("thread_id", worked.to_string()),
            ("reply_to_message_id", target.to_string()),
            ("text_body", text.to_owned()),
        ];
        site.post(site.member, &reply_form, &fields).await
    };
    let (code, body) = html(send(reply.message_id, "Thanks, that works").await).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let pane = thread_pane(&site, site.member, room, worked).await;
    let answer = newest_human(&d, worked).await;
    let entry = between(&pane, &format!(r#"id="room-entry-{answer}""#), "</p>");
    assert!(
        entry.contains(&format!(r##"href="#room-entry-{}""##, reply.message_id)),
        "{entry}"
    );
    let addressees = between(
        &pane,
        &format!(r#"id="room-entry-{answer}""#),
        r#"id="room-turns-"#,
    );
    assert!(addressees.contains("(reply)"), "{addressees}");
    // A message falls out of the window behind the page's newest messages; a reply to it names
    // its author without a link. (A thread of people's messages only: published agent entries
    // are immutable, and the filler is moved back to pass the thread's hourly guard.)
    let (far, old) = ask(&d, room, &[], "an old point").await;
    for round in 0..crate::entities::message_view::THREAD_HISTORY_LIMIT {
        if round % 50 == 0 {
            backdate(&d, far).await;
        }
        ask_in(&d, room, Some(far), &[], &format!("filler {round}")).await;
    }
    backdate(&d, far).await;
    let fields = [
        ("company_id", site.company.to_string()),
        ("channel_id", room.to_string()),
        ("thread_id", far.to_string()),
        ("reply_to_message_id", old.to_string()),
        ("text_body", "Back to the start".to_owned()),
    ];
    let (code, body) = html(site.post(site.member, &reply_form, &fields).await).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let pane = thread_pane(&site, site.member, room, far).await;
    let late = newest_human(&d, far).await;
    let entry = between(&pane, &format!(r#"id="room-entry-{late}""#), "</p>");
    assert!(
        entry.contains(&format!(
            "Replying to {} (an earlier message)",
            label_of(&d, owner).await
        )),
        "{entry}"
    );
    assert!(!entry.contains("href=\"#room-entry-"), "{entry}");
    assert!(
        !pane.contains(&format!(r#"id="room-entry-{old}""#)),
        "the target is out of the window"
    );
    assert!(
        pane.contains("Showing up to 200 newest messages."),
        "the page-window notice"
    );
}

/// Move the whole thread an hour and more into the past, keeping its order.
async fn backdate(d: &Deployment, thread: Uuid) {
    sqlx::query(
        "UPDATE thread_messages SET created_at = created_at - interval '2 hours' \
         WHERE company_id = $1 AND thread_id = $2",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .execute(d.p().pool())
    .await
    .unwrap();
}

/// The newest person-written message in the thread.
async fn newest_human(d: &Deployment, thread: Uuid) -> Uuid {
    sqlx::query_scalar(
        "SELECT message.id FROM thread_messages AS association JOIN messages AS message \
           ON message.company_id = association.company_id AND message.id = association.message_id \
         WHERE association.company_id = $1 AND association.thread_id = $2 AND message.role <> 'agent' \
         ORDER BY message.created_at DESC, message.id DESC LIMIT 1",
    )
    .bind(d.fixture.target.company.as_uuid())
    .bind(thread)
    .fetch_one(d.p().pool())
    .await
    .unwrap()
}

/// The shipped reviewed agent workflow (`AgentWorkflow::reviewed`) with `reviewer` fixed in the
/// source: a room member binding carries no parameters (`provisioned_room_binding`).
fn reviewed_source(reviewer: Uuid) -> Value {
    let mut source: Value = serde_yaml::from_str(include_str!(
        "../../../application/workflow/fixtures/reviewed-support.yaml"
    ))
    .unwrap();
    source["parameter_schema"] = json!({"type": "object", "additionalProperties": false});
    source["steps"]["review"]["with"]["reviewers"] =
        json!({"literal": [{"kind": "principal", "id": reviewer}]});
    source
}

#[tokio::test]
async fn room_ui_awaiting_review_links_the_decision_for_its_reviewer_only() {
    // The draft step runs on the deployment's assistant model.
    let d = Box::pin(Deployment::new(vec![LlmTurn::text(
        json!({"body": "Draft answer"}).to_string(),
    )]))
    .await;
    let site = Site::on(&d).await;
    let member = site.principal(&d, site.member).await;
    let idle = scripted_scenario(vec![]).await;
    Box::pin(scripted_agent(&d, "careful", &idle.base_url)).await;
    let example =
        crate::application::workflow::channel_reply::examples::response_examples().remove(0);
    Box::pin(own_workflow_with(
        &d,
        "careful",
        reviewed_source(member),
        example.contract,
        BTreeMap::new(),
        Some(json!({})),
    ))
    .await;
    let (careful, owner) = (
        agent_principal(&d, "careful").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "reviews", &[owner, member, careful]).await;
    let (thread, request) = ask(
        &d,
        room,
        &[(careful, handle_of(&d, careful).await)],
        "please draft",
    )
    .await;
    Box::pin(d.run_until("the draft waits for its review", async || {
        d.count(
            "SELECT count(*) FROM workflow_decisions WHERE company_id = $1 AND submitted_at IS NULL",
        )
        .await
            == 1
    }))
    .await;
    let decision: Uuid =
        sqlx::query_scalar("SELECT id FROM workflow_decisions WHERE company_id = $1")
            .bind(d.fixture.target.company.as_uuid())
            .fetch_one(d.p().pool())
            .await
            .unwrap();
    // The reviewer's chip links to the decision; the owner, a member who is not its reviewer,
    // reads the same state without the link.
    let pane = thread_pane(&site, site.member, room, thread).await;
    let chips = turns_of(&pane, request);
    assert!(
        chips.contains(r#"data-turn-state="awaiting_review""#),
        "{chips}"
    );
    assert!(
        chips.contains(&format!(r#"href="/ui/workflow-decisions/{decision}""#)),
        "{chips}"
    );
    let pane = thread_pane(&site, site.owner, room, thread).await;
    let chips = turns_of(&pane, request);
    assert!(
        chips.contains(r#"data-turn-state="awaiting_review""#),
        "{chips}"
    );
    assert!(chips.contains("Awaiting review"));
    assert!(!chips.contains("/ui/workflow-decisions/"), "{chips}");

    // 05A item 5, D1.4 (09R-P05-B1-R1-F3): the reviewer writing an approval into the room, plainly
    // and as a reply to the request, settles nothing; the decision UI stays the only way.
    let reply = format!("/ui/reply?company_id={}&channel_id={room}", site.company);
    for (text, reply_to) in [
        ("Approved, go ahead", None),
        ("Approved: go ahead and send it", Some(request)),
    ] {
        let mut fields = vec![
            ("company_id", site.company.to_string()),
            ("channel_id", room.to_string()),
            ("thread_id", thread.to_string()),
            ("text_body", text.to_owned()),
            ("mentions", "[]".to_owned()),
        ];
        if let Some(target) = reply_to {
            fields.push(("reply_to_message_id", target.to_string()));
        }
        let (code, body) = html(site.post(site.member, &reply, &fields).await).await;
        assert_eq!(code, StatusCode::OK, "{body}");
        assert!(
            !body.contains("alert-error"),
            "{}",
            between(&body, "alert-error", "</div>")
        );
    }
    Box::pin(d.run_until("the approvals are processed", async || {
        d.count(
            "SELECT count(*) FROM workflow_message_intents \
             WHERE company_id = $1 AND state IN ('pending', 'claimed')",
        )
        .await
            == 0
    }))
    .await;
    assert_eq!(
        d.count(
            "SELECT count(*) FROM workflow_decisions WHERE company_id = $1 AND submitted_at IS NULL"
        )
        .await,
        1,
        "the decision is still open"
    );
    let published: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM messages WHERE company_id = $1 AND author_principal_id = $2",
    )
    .bind(site.company)
    .bind(careful)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(published, 0, "no reply was published");
    let pane = thread_pane(&site, site.member, room, thread).await;
    let stored: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM messages AS message JOIN thread_messages AS association \
           ON association.company_id = message.company_id AND association.message_id = message.id \
         WHERE message.company_id = $1 AND association.thread_id = $2 \
           AND message.clean_text_body LIKE 'Approved%'",
    )
    .bind(site.company)
    .bind(thread)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    assert_eq!(
        stored,
        2,
        "both were posted; the pane shows {}",
        pane.matches("Approved").count()
    );
    let chips = turns_of(&pane, request);
    assert!(
        chips.contains(r#"data-turn-state="awaiting_review""#)
            && chips.contains(&format!(r#"href="/ui/workflow-decisions/{decision}""#)),
        "{chips}"
    );
}

#[tokio::test]
async fn room_ui_refusals_pause_and_the_discussions_panel() {
    let d = Box::pin(Deployment::new(Vec::new())).await;
    let site = Site::on(&d).await;
    let member = site.principal(&d, site.member).await;
    // `plain` cannot answer in rooms: no member binding, so its turns are refused.
    let idle = scripted_scenario(vec![]).await;
    Box::pin(scripted_agent(&d, "plain", &idle.base_url)).await;
    Box::pin(ask_back_workflow(&d, "plain", false)).await;
    let (assistant, plain, owner) = (
        agent_principal(&d, "assistant").await,
        agent_principal(&d, "plain").await,
        owner_principal(&d).await,
    );
    let room = open_room(&d, "refusals", &[owner, member, assistant, plain]).await;
    let (refused, to_plain) =
        ask(&d, room, &[(plain, handle_of(&d, plain).await)], "can you?").await;
    assert_eq!(
        turn_state(&d, refused).await,
        ("refused".into(), Some("room.unavailable".into()))
    );
    let pane = thread_pane(&site, site.member, room, refused).await;
    let chips = turns_of(&pane, to_plain);
    assert!(chips.contains(r#"data-turn-state="refused""#), "{chips}");
    assert!(
        chips.contains("The agent cannot answer in rooms"),
        "{chips}"
    );
    assert!(
        !chips.contains("data-history-omitted"),
        "a turn with no preparation carries no history note"
    );

    // Twenty-one requests open twenty-one discussions; the panel shows the newest twenty, open
    // ones first, and says so. The engine never runs, so every turn stays queued.
    let assistant_handle = handle_of(&d, assistant).await;
    let (busy, first) = ask(&d, room, &[(assistant, assistant_handle.clone())], "one").await;
    for round in 1..=crate::entities::room_timeline::ROOM_DISCUSSION_PANEL_LIMIT {
        ask_in(
            &d,
            room,
            Some(busy),
            &[(assistant, assistant_handle.clone())],
            &format!("request {round}"),
        )
        .await;
    }
    let pane = thread_pane(&site, site.member, room, busy).await;
    assert!(turns_of(&pane, first).contains(r#"data-turn-state="queued""#));
    let panel = between(&pane, r#"id="room-discussions""#, "</details>");
    assert_eq!(
        panel.matches("data-discussion=").count(),
        crate::entities::room_timeline::ROOM_DISCUSSION_PANEL_LIMIT,
        "{panel}"
    );
    assert!(panel.contains("Showing the newest 20 discussions."));
    assert!(panel.contains(r#"data-discussion-state="open""#));
    let banner = between(&pane, r#"id="room-pause""#, "</form>");
    assert!(banner.contains(r#"data-paused="false""#), "{banner}");

    // Pause through the route: members may, the admin (who cannot read) and the outsider find no
    // such thread. The queued turns are cancelled `room.paused`, and resume restarts nothing.
    let pause = format!("/ui/rooms/{room}/threads/{busy}/pause");
    let fields = [("company_id", site.company.to_string())];
    for user in [site.admin, site.outsider] {
        assert_eq!(
            site.post(user, &pause, &fields).await.status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            site.get(
                user,
                &format!(
                    "/ui/messages?company_id={}&channel_id={room}&thread_id={busy}",
                    site.company
                ),
                true,
            )
            .await
            .status(),
            StatusCode::NOT_FOUND,
            "G6: an unreadable room thread is not found"
        );
    }
    let banner = page(site.post(site.member, &pause, &fields).await).await;
    assert!(banner.contains(r#"data-paused="true""#), "{banner}");
    assert!(
        banner.contains(&label_of(&d, member).await),
        "names who paused"
    );
    let pane = thread_pane(&site, site.owner, room, busy).await;
    let chips = turns_of(&pane, first);
    assert!(chips.contains(r#"data-turn-state="cancelled""#), "{chips}");
    assert!(
        chips.contains("Agent work in this thread was paused"),
        "{chips}"
    );
    let panel = between(&pane, r#"id="room-discussions""#, "</details>");
    assert!(
        !panel.contains(r#"data-discussion-state="open""#),
        "{panel}"
    );
    let resume = format!("/ui/rooms/{room}/threads/{busy}/resume");
    let banner = page(site.post(site.member, &resume, &fields).await).await;
    assert!(banner.contains(r#"data-paused="false""#), "{banner}");
    assert_eq!(
        d.count("SELECT count(*) FROM room_turns WHERE company_id = $1 AND state IN ('queued', 'active')")
            .await,
        0,
        "resume restarts nothing"
    );

    // A spent department budget refuses the next turn at admission (`budget.unit_exhausted`).
    let unit: Uuid = sqlx::query_scalar(
        "SELECT id FROM departments WHERE company_id = $1 AND parent_id IS NULL",
    )
    .bind(site.company)
    .fetch_one(d.p().pool())
    .await
    .unwrap();
    crate::application::use_cases::company::CompanyPersistence::set_unit_budget(
        d.p(),
        site.owner,
        site.company,
        unit,
        "day",
        1,
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO unit_spend (company_id, unit_id, period, period_start, spent_micros) \
         VALUES ($1, $2, 'day', date_trunc('day', clock_timestamp() AT TIME ZONE 'UTC') \
         AT TIME ZONE 'UTC', 1)",
    )
    .bind(site.company)
    .bind(unit)
    .execute(d.p().pool())
    .await
    .unwrap();
    let (spent, to_assistant) = ask(&d, room, &[(assistant, assistant_handle)], "one more").await;
    Box::pin(
        d.run_until("the turn was refused for the budget", async || {
            turn_state(&d, spent).await.0 == "refused"
        }),
    )
    .await;
    assert_eq!(
        turn_state(&d, spent).await,
        ("refused".into(), Some("budget.unit_exhausted".into()))
    );
    let pane = thread_pane(&site, site.member, room, spent).await;
    let chips = turns_of(&pane, to_assistant);
    assert!(
        chips.contains("The department&#39;s budget is used up"),
        "{chips}"
    );
}

mod wording {
    //! 09R-P05-D1 D1.9 [F3]: inside a room region the product never says desk, inside a desk
    //! region never room; the regions are found by the attributes the markup sets, over the real
    //! handlers' pages.
    use super::*;
    use html5ever::{parse_document, tendril::TendrilSink};
    use markup5ever_rcdom::{Handle, NodeData, RcDom};

    fn attribute(node: &Handle, key: &str) -> Option<String> {
        let NodeData::Element { attrs, .. } = &node.data else {
            return None;
        };
        attrs
            .borrow()
            .iter()
            .find(|attr| attr.name.local.as_ref() == key)
            .map(|attr| attr.value.to_string())
    }

    fn tag(node: &Handle) -> Option<String> {
        match &node.data {
            NodeData::Element { name, .. } => Some(name.local.to_string()),
            _ => None,
        }
    }

    /// The words a person can read or hear in `node`: text, and the attributes shown as text or
    /// spoken (labels, placeholders, titles, confirm prompts). Scripts and styles are code.
    fn words(node: &Handle, out: &mut String) {
        if matches!(tag(node).as_deref(), Some("script" | "style")) {
            return;
        }
        if let NodeData::Text { contents } = &node.data {
            out.push_str(&contents.borrow());
            out.push(' ');
        }
        for key in [
            "aria-label",
            "placeholder",
            "title",
            "hx-confirm",
            "data-confirm",
        ] {
            if let Some(value) = attribute(node, key) {
                out.push_str(&value);
                out.push(' ');
            }
        }
        for child in node.children.borrow().iter() {
            words(child, out);
        }
    }

    /// The words of every element `select` picks, at least one.
    fn regions(html: &str, select: impl Fn(&Handle) -> bool) -> Vec<String> {
        let document = parse_document(RcDom::default(), Default::default()).one(html);
        let mut found = Vec::new();
        let mut stack = vec![document.document.clone()];
        while let Some(node) = stack.pop() {
            if select(&node) {
                let mut text = String::new();
                words(&node, &mut text);
                found.push(text);
                continue;
            }
            stack.extend(node.children.borrow().iter().cloned());
        }
        assert!(!found.is_empty(), "no region matched");
        found
    }

    fn says(text: &str, word: &str) -> bool {
        regex::Regex::new(&format!(r"(?i)\b{word}s?\b"))
            .unwrap()
            .is_match(text)
    }

    fn pane(kind: &'static str, pane: &'static str) -> impl Fn(&Handle) -> bool {
        move |node| {
            attribute(node, "id").as_deref() == Some("detail-pane")
                && attribute(node, "data-kind").as_deref() == Some(kind)
                && attribute(node, "data-pane").as_deref() == Some(pane)
        }
    }

    fn column(kind: &'static str) -> impl Fn(&Handle) -> bool {
        move |node| {
            attribute(node, "id").as_deref() == Some("thread-column")
                && attribute(node, "data-kind").as_deref() == Some(kind)
        }
    }

    fn assert_room_words(text: &str, region: &str) {
        assert!(
            !says(text, "desk"),
            "a room region says desk ({region}): {text}"
        );
    }

    fn assert_desk_words(text: &str, region: &str) {
        assert!(
            !says(text, "room"),
            "a desk region says room ({region}): {text}"
        );
    }

    #[tokio::test]
    async fn room_ui_wording_room_regions_say_room_and_desk_regions_say_desk() {
        let d = Box::pin(Deployment::new(Vec::new())).await;
        let site = Site::on(&d).await;
        let member = site.principal(&d, site.member).await;
        let owner = owner_principal(&d).await;
        let assistant = agent_principal(&d, "assistant").await;
        let room = open_room(&d, "words", &[owner, member, assistant]).await;
        let (room_thread, _) = ask(&d, room, &[], "a room message").await;
        // A desk thread whose own subject names nothing (`ask`'s fixture subject says "Room").
        let owner_email: String = sqlx::query_scalar("SELECT email::text FROM users WHERE id = $1")
            .bind(site.owner)
            .fetch_one(d.p().pool())
            .await
            .unwrap();
        let desk_thread = d
            .threads
            .ingest_canonical(
                CanonicalMessageIngress::new(
                    site.company,
                    AddressTarget::Desk(d.channel),
                    crate::application::ports::thread::qualified_email_identity(owner_email)
                        .unwrap(),
                    "a question for the team",
                    IngressOrigin::TrustedApplication,
                )
                .with_subject("A question"),
            )
            .await
            .unwrap()
            .inbound_message
            .expect("a stored message")
            .thread_id;
        let company = site.company;
        let get = async |path: String| page(site.get(site.owner, &path, false).await).await;
        let fragment = async |path: String| page(site.get(site.owner, &path, true).await).await;

        let room_page = get(format!(
            "/ui?company_id={company}&channel_id={room}&thread_id={room_thread}"
        ))
        .await;
        for text in regions(&room_page, pane("room", "thread")) {
            assert_room_words(&text, "room thread pane");
        }
        for text in regions(&room_page, column("room")) {
            assert_room_words(&text, "room thread column");
        }
        // The sidebar lists both kinds, each under its own heading.
        assert!(room_page.contains(r#"data-sidebar-group="desks">Desks<"#));
        assert!(room_page.contains(r#"data-sidebar-group="rooms">Rooms<"#));
        assert!(room_page.contains(r#"data-sidebar-group="direct">Direct<"#));
        let compose = fragment(format!(
            "/ui/compose?company_id={company}&channel_id={room}"
        ))
        .await;
        for text in regions(&compose, pane("room", "compose")) {
            assert_room_words(&text, "room compose pane");
        }
        let reply = fragment(format!(
            "/ui/reply?company_id={company}&channel_id={room}&thread_id={room_thread}"
        ))
        .await;
        for text in regions(&reply, pane("room", "reply")) {
            assert_room_words(&text, "room reply pane");
        }
        let list = get(format!("/ui/rooms?company_id={company}")).await;
        for text in regions(&list, |node| {
            attribute(node, "data-kind").as_deref() == Some("room")
        }) {
            assert_room_words(&text, "rooms list row");
        }
        let settings = get(format!("/ui/rooms/{room}?company_id={company}")).await;
        for text in regions(&settings, |node| {
            tag(node).as_deref() == Some("main")
                && attribute(node, "data-kind").as_deref() == Some("room")
        }) {
            assert_room_words(&text, "room settings");
        }

        let desk_page = get(format!(
            "/ui?company_id={company}&channel_id={}&thread_id={desk_thread}",
            d.channel
        ))
        .await;
        for text in regions(&desk_page, pane("desk", "thread")) {
            assert_desk_words(&text, "desk thread pane");
        }
        for text in regions(&desk_page, column("desk")) {
            assert_desk_words(&text, "desk thread column");
        }
        let compose = fragment(format!(
            "/ui/compose?company_id={company}&channel_id={}",
            d.channel
        ))
        .await;
        for text in regions(&compose, pane("desk", "compose")) {
            assert_desk_words(&text, "desk compose pane");
        }
        let reply = fragment(format!(
            "/ui/reply?company_id={company}&channel_id={}&thread_id={desk_thread}",
            d.channel
        ))
        .await;
        for text in regions(&reply, pane("desk", "reply")) {
            assert_desk_words(&text, "desk reply pane");
        }
        let desks = get(format!("/companies/{company}/channels")).await;
        for text in regions(&desks, |node| {
            attribute(node, "data-kind").as_deref() == Some("desk")
        }) {
            assert_desk_words(&text, "desks list row");
        }
    }
}
