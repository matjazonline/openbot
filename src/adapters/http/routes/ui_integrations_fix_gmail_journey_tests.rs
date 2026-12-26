use super::*;

#[tokio::test]
async fn vault_google_e2e_mcp_fix_gmail_signed_draft_and_fresh_read_rerun() {
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    Box::pin(fix_gmail_journey(&journey, DraftReplyOutcome::Returned)).await;
}

#[tokio::test]
async fn vault_google_e2e_mcp_fix_gmail_uncertain_draft_and_reconciliation() {
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    Box::pin(fix_gmail_journey(&journey, DraftReplyOutcome::Dropped)).await;
}

#[tokio::test]
async fn vault_google_e2e_mcp_fix_gmail_uncertain_draft_expired_lease_recovery() {
    let journey = Box::pin(Journey::for_app(DRAFT_APP)).await;
    Box::pin(fix_gmail_journey(&journey, DraftReplyOutcome::Expired)).await;
}

#[derive(Clone, Copy)]
enum DraftReplyOutcome {
    Returned,
    Dropped,
    Expired,
}

struct DraftJourneyForms {
    search: Uuid,
    reply_path: String,
    reply_command: String,
}

async fn fix_gmail_forms(journey: &Journey, api: &Api) -> DraftJourneyForms {
    let a = Box::pin(connect(journey)).await;
    let b = Box::pin(second_mailbox(journey, "fix-gmail-other-mailbox", None)).await;
    let search = Box::pin(api.publish(SEARCH, a, &["search_threads"], json!({}))).await;
    let thread = Box::pin(api.publish(THREAD, a, &["get_thread"], json!({}))).await;
    let other_thread = Box::pin(api.publish(THREAD, b, &["get_thread"], json!({}))).await;
    let search_id = search.rsplit('/').next().unwrap();
    let first = Box::pin(submit_search_form(
        api,
        &format!(
            "/ui/workflow-runs/gmail-selection?company_id={}&binding_id={search_id}",
            api.company
        ),
        Some("subject:Thursday"),
    ))
    .await;
    Box::pin(drive_fixture(journey, first)).await;
    let page = choice_page(api, first, execution(journey, first).await, None).await;
    let continuation = selection_link(&page, "Next search page");
    let next = Box::pin(submit_search_form(api, &continuation, None)).await;
    Box::pin(drive_fixture(journey, next)).await;
    let page = choice_page(api, next, execution(journey, next).await, None).await;
    assert!(!binding_choice(
        &page,
        other_thread.rsplit('/').next().unwrap()
    ));
    let selection = selection_link(&page, "Choose a thread");
    assert!(selection.contains(thread.rsplit('/').next().unwrap()));
    let thread_run = Box::pin(submit_search_form(api, &selection, None)).await;
    Box::pin(drive_fixture(journey, thread_run)).await;

    let owner = journey.fixture.owner.id;
    let draft = Box::pin(draft_binding(journey, api, a, &[owner])).await;
    let other_draft = Box::pin(draft_binding(journey, api, b, &[owner])).await;
    let page = choice_page(api, thread_run, execution(journey, thread_run).await, None).await;
    assert!(!binding_choice(
        &page,
        other_draft.rsplit('/').next().unwrap()
    ));
    let reply = selection_link(&page, "Choose a message to reply to");
    assert!(reply.contains(draft.rsplit('/').next().unwrap()));
    let (status, page) = response_text(api.ui_get(&reply).await).await;
    assert_eq!(status, StatusCode::OK);
    let reply_command = rendered_command(page.split_once("<h2>Message B ·").unwrap().1);
    let reply_path = reply.split_once("&run_id=").unwrap().0.to_owned();
    DraftJourneyForms {
        search: first,
        reply_path,
        reply_command,
    }
}

fn draft_form_run(response: &Response) -> Uuid {
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    response.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .split_once("run_id=")
        .unwrap()
        .1
        .parse()
        .unwrap()
}

async fn fix_gmail_journey(journey: &Journey, outcome: DraftReplyOutcome) {
    let agent = Box::pin(agent_with_prompt(journey, REPLY_PROMPT, GEMINI_REPLY_MODEL)).await;
    let api = Api::new(journey).await;
    let forms = Box::pin(fix_gmail_forms(journey, &api)).await;
    let mut model = scripted_gemini(json!([gemini_signed_answer(GEMINI_SIGNATURE)])).await;
    register_scripted_agent_base_url(agent, &model.base_url);
    let fields = [
        ("command", forms.reply_command.as_str()),
        ("accept", "on"),
        ("recipient_confirmed", "on"),
    ];
    let run = draft_form_run(&api.ui_form(&forms.reply_path, &fields).await);
    Box::pin(drive_fixture(journey, run)).await;
    assert_eq!(model.observed().len(), 1);
    assert_gemini_turn(&gemini_checkpoint(journey, run).await);

    let decision = single_gemini_decision(journey, run, None).await;
    let path = format!("/workflow-decisions/{decision}");
    let review = api.request("GET", &path, json!(null), StatusCode::OK).await;
    let expected = json!({"replyToMessageId":"B","to":["ben@example.test"],"subject":"Re: Selected","body":GEMINI_REPLY});
    assert_eq!(review["proposal"]["arguments"], expected);
    assert!(journey.server.gmail_drafts().is_empty());
    assert_eq!(journey.server.gmail_calls().len(), 4);
    api.request(
        "POST",
        &format!("{path}/submit"),
        json!({
            "command_key":"integrated-review","expected_revision":review["revision"],
            "expected_artifact":review["artifact_digest"],"choice":"approve","data":{}
        }),
        StatusCode::OK,
    )
    .await;
    let expired_scope = if matches!(outcome, DraftReplyOutcome::Expired) {
        let scope = Box::pin(repair_tests::interrupt_and_expire_gmail_draft(journey, run)).await;
        Box::pin(recover_expired_draft(journey, scope)).await;
        assert_expired_draft_retired(journey, scope).await;
        Some(scope)
    } else {
        if matches!(outcome, DraftReplyOutcome::Dropped) {
            journey.server.drop_gmail_draft_reply();
        }
        Box::pin(drive_fixture(journey, run)).await;
        None
    };
    assert_eq!(
        single_gemini_decision(journey, run, Some("approve")).await,
        decision
    );
    assert_integrated_draft(journey, &expected);

    let counts = selection_counts(journey).await;
    assert_eq!(
        draft_form_run(&api.ui_form(&forms.reply_path, &fields).await),
        run
    );
    Box::pin(drive_fixture(journey, run)).await;
    if let Some(scope) = expired_scope {
        Box::pin(assert_stale_draft_job_inert(journey, scope)).await;
    }
    assert_eq!(selection_counts(journey).await, counts);
    assert_integrated_draft(journey, &expected);
    assert!(model.observed().is_empty());
    let location = format!("/ui/workflow-runs?company_id={}&run_id={run}", api.company);
    let (status, pane) = response_text(api.ui_get(&location).await).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!pane.contains(&format!("hx-post=\"/ui/workflow-runs/{run}/rerun")));
    match outcome {
        DraftReplyOutcome::Returned => {
            execution(journey, run).await;
            let response = api
                .ui_form(
                    &format!(
                        "/ui/workflow-runs/{}/rerun?company_id={}",
                        forms.search, api.company
                    ),
                    &[("command_key", "open-fresh-search")],
                )
                .await;
            let url = response.headers()["HX-Redirect"].to_str().unwrap();
            let (status, page) = response_text(api.ui_get(url).await).await;
            assert_eq!(status, StatusCode::OK);
            assert!(page.contains("name=\"accept\""));
            let command: serde_json::Value =
                serde_json::from_str(&rendered_command(&page)).unwrap();
            assert_eq!(command["rerun_of"], json!(forms.search));
            assert_eq!(selection_counts(journey).await, counts);
        }
        DraftReplyOutcome::Dropped | DraftReplyOutcome::Expired => {
            assert!(
                pane.contains(
                    "Check Gmail Drafts, Calendar, or the target Google Sheet before starting a fresh selection."
                )
            );
            Box::pin(reconcile_integrated_draft(
                journey,
                &api,
                run,
                expired_scope,
            ))
            .await;
            assert_integrated_draft(journey, &expected);
        }
    }
    assert_eq!(
        single_gemini_decision(journey, run, Some("approve")).await,
        decision
    );
    assert_eq!(model.finish().await.unwrap(), 1);
}

fn assert_integrated_draft(journey: &Journey, expected: &serde_json::Value) {
    let calls = journey.server.gmail_calls();
    let names = calls
        .iter()
        .map(|call| call["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "search_threads",
            "search_threads",
            "get_thread",
            "get_message",
            "create_draft"
        ]
    );
    assert_eq!(calls[2]["arguments"]["threadId"], "T");
    assert_eq!(calls[3]["arguments"]["messageId"], "B");
    let drafts = journey.server.gmail_drafts();
    assert_eq!(drafts.len(), 1);
    assert_eq!(&drafts[0]["arguments"], expected);
    assert_eq!(drafts[0]["threadId"], "T");
}

async fn reconcile_integrated_draft(
    journey: &Journey,
    api: &Api,
    run: Uuid,
    expired_scope: Option<crate::application::workflow::activation::ActivationRequest>,
) {
    let pool = journey.env.persistence.pool();
    let location = format!("/workflow-runs/{run}");
    let waiting = api
        .request("GET", &location, json!(null), StatusCode::OK)
        .await;
    assert_eq!(waiting["state"], "waiting");
    assert_eq!(waiting["waiting_reason"], "reconciliation");
    api.request(
        "POST",
        &format!("{location}/retry"),
        json!({
            "expected_revision":waiting["revision"],"command_key":"uncertain-retry"
        }),
        StatusCode::CONFLICT,
    )
    .await;
    let (status, pane) = response_text(
        api.ui_form(
            &format!("/ui/workflow-runs/{run}/rerun?company_id={}", api.company),
            &[("command_key", "uncertain-rerun")],
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(pane.contains("require a fresh selection"));
    assert!(!pane.contains(&format!("hx-post=\"/ui/workflow-runs/{run}/retry")));

    let marker: serde_json::Value = sqlx::query_scalar(
        "SELECT jsonb_build_object('execution_id',intent.execution_id,'invocation_id',intent.id,
                    'argument_digest',intent.argument_digest,'marker_id',dispatch.id)
         FROM workflow_action_intents AS intent JOIN workflow_action_dispatches AS dispatch
           ON dispatch.company_id=intent.company_id AND dispatch.invocation_id=intent.id
         WHERE intent.company_id=$1 AND intent.run_id=$2 AND intent.operation_key='create_draft'",
    )
    .bind(api.company)
    .bind(run)
    .fetch_one(pool)
    .await
    .unwrap();
    let execution_id = parse_id(&marker["execution_id"]);
    let invocation = parse_id(&marker["invocation_id"]);
    if let Some(scope) = expired_scope {
        assert_eq!(scope.execution.as_uuid(), execution_id);
    }
    let mut command = marker;
    command["target"] = json!({"kind":"remote"});
    command["expected_revision"] = waiting["revision"].clone();
    command["command_key"] = json!("synthetic-unknown-draft");
    command["evidence"] =
        json!({"kind":"unknown_note","claimed":"unknown","note":"Provider reply was lost"});
    let route = format!("{location}/reconciliations");
    let evidence = api
        .request("POST", &route, command.clone(), StatusCode::OK)
        .await;
    assert_eq!(evidence["outcome"], json!({"kind":"unknown_recorded"}));
    assert!(!evidence["evidence_id"].is_null());
    let replay = api.request("POST", &route, command, StatusCode::OK).await;
    assert_eq!(replay["evidence_id"], evidence["evidence_id"]);
    assert_eq!(replay["replayed"], true);
    Box::pin(drive_fixture(journey, run)).await;
    if let Some(scope) = expired_scope {
        Box::pin(assert_stale_draft_job_inert(journey, scope)).await;
    }
    let settled = api
        .request("GET", &location, json!(null), StatusCode::OK)
        .await;
    assert_eq!(settled["state"], "waiting");
    assert_eq!(settled["waiting_reason"], "reconciliation");
    api.request(
        "POST",
        &format!("{location}/cancel"),
        json!({
            "expected_revision":settled["revision"],"command_key":"cancel-uncertain-draft"
        }),
        StatusCode::OK,
    )
    .await;
    Box::pin(drive_fixture(journey, run)).await;
    if let Some(scope) = expired_scope {
        Box::pin(assert_stale_draft_job_inert(journey, scope)).await;
    }
    let cancelled = api
        .request("GET", &location, json!(null), StatusCode::OK)
        .await;
    assert_eq!(cancelled["state"], "cancelled");
    let counts: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM workflow_action_receipts WHERE company_id=$1 AND invocation_id=$2),
                (SELECT count(*) FROM workflow_action_receipts WHERE company_id=$1 AND execution_id=$3),
                (SELECT count(*) FROM workflow_action_evidence WHERE company_id=$1 AND invocation_id=$2)"
    ).bind(api.company).bind(invocation).bind(execution_id).fetch_one(pool).await.unwrap();
    assert_eq!(counts, (0, 0, 1));
}

async fn recover_expired_draft(
    journey: &Journey,
    scope: crate::application::workflow::activation::ActivationRequest,
) {
    use crate::application::workflow::{
        lease::{LeasePolicy, WorkflowWorkerId},
        polling::{PollCandidate, PollPolicy, PollWork, WorkflowFairPolling, WorkflowPolling},
        worker::{WorkDisposition, WorkflowWorker},
    };
    use std::time::Duration;

    let persistence = journey.env.persistence.as_ref();
    let worker = WorkflowWorker {
        port: persistence,
        handler: journey.engine.handler(),
        notices: Some(journey.env.workflow.decision_notices()),
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: LeasePolicy::new(Duration::from_secs(30)).unwrap(),
        poll: PollPolicy::new(Duration::from_secs(1), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let expected = PollCandidate {
        scope,
        work: PollWork::ExpiredLease,
    };
    let page = persistence.poll_fair(worker.worker, 16).await.unwrap();
    assert_eq!(
        page.candidates,
        vec![expected],
        "production poller must surface the expired draft job for recovery"
    );
    let shutdown = tokio_util::sync::CancellationToken::new();
    let disposition = Box::pin(worker.process(expected, &shutdown)).await.unwrap();
    assert_eq!(disposition, WorkDisposition::Done);
    assert!(
        persistence
            .poll_work(None, 16)
            .await
            .unwrap()
            .candidates
            .is_empty(),
        "no pending or expired work should remain after draft retirement"
    );
}

async fn assert_stale_draft_job_inert(
    journey: &Journey,
    scope: crate::application::workflow::activation::ActivationRequest,
) {
    use crate::application::workflow::{
        lease::{LeasePolicy, WorkflowLeaseRecovery, WorkflowLeases, WorkflowWorkerId},
        polling::{PollCandidate, PollPolicy, PollWork, WorkflowFairPolling, WorkflowPolling},
        worker::{WorkDisposition, WorkflowWorker},
    };
    use std::time::Duration;

    let persistence = journey.env.persistence.as_ref();
    let worker = WorkflowWorker {
        port: persistence,
        handler: journey.engine.handler(),
        notices: Some(journey.env.workflow.decision_notices()),
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: LeasePolicy::new(Duration::from_secs(30)).unwrap(),
        poll: PollPolicy::new(Duration::from_secs(1), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    assert!(
        persistence
            .poll_work(None, 16)
            .await
            .unwrap()
            .candidates
            .is_empty()
    );
    assert!(
        persistence
            .poll_fair(worker.worker, 16)
            .await
            .unwrap()
            .candidates
            .is_empty()
    );
    assert!(
        persistence
            .claim_io(scope, worker.worker, worker.lease)
            .await
            .unwrap()
            .is_none(),
        "stale retired draft job must never grant a new lease"
    );
    assert!(
        !persistence
            .retire_expired_io(scope, worker.lease)
            .await
            .unwrap(),
        "stale retired draft job must not retire a second time"
    );
    let shutdown = tokio_util::sync::CancellationToken::new();
    assert_eq!(
        Box::pin(worker.process(
            PollCandidate {
                scope,
                work: PollWork::Job,
            },
            &shutdown,
        ))
        .await
        .unwrap(),
        WorkDisposition::Deferred,
        "dispatching the stale draft job must not lease or resume execution"
    );
    assert_eq!(
        Box::pin(worker.process(
            PollCandidate {
                scope,
                work: PollWork::ExpiredLease,
            },
            &shutdown,
        ))
        .await
        .unwrap(),
        WorkDisposition::Done,
    );
    assert_eq!(
        Box::pin(worker.process(
            PollCandidate {
                scope,
                work: PollWork::Wait,
            },
            &shutdown,
        ))
        .await
        .unwrap(),
        WorkDisposition::Done,
    );
    assert_expired_draft_retired(journey, scope).await;
    let active_leases: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM background_tasks AS job
         JOIN workflow_executions AS execution
           ON execution.company_id=job.company_id AND execution.id=job.workflow_execution_id
         WHERE execution.company_id=$1 AND execution.run_id=$2 AND job.status='processing'",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(persistence.pool())
    .await
    .unwrap();
    assert_eq!(active_leases, 0);
}

async fn assert_expired_draft_retired(
    journey: &Journey,
    scope: crate::application::workflow::activation::ActivationRequest,
) {
    let pool = journey.env.persistence.pool();
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT count(*),
                count(*) FILTER (WHERE workflow_retirement='expired')
         FROM task_attempts WHERE task_id=$1",
    )
    .bind(scope.job.0)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        counts,
        (2, 1),
        "the draft job must have only the pre-approval park and one expired applied-draft attempt"
    );
}
