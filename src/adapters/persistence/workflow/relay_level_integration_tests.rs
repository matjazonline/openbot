//! Plan 12 (`12R-P02`): end-to-end integration verification of carried relay levels.
//!
//! - Check 1 (`relay_level_integration_every_level_reader_agrees_across_a_relayed_hop`):
//!   release evaluation, `message_internal_relays`, inbound `messages` stamp, asked run admission
//!   ceiling, history `audience_on`, memory `destination_level_on`, and asked desk viewers all
//!   agree across a real relayed hop.
//! - Check 3 (`relay_level_integration_readme_sales_to_finance_example_end_to_end`):
//!   the README Sales -> Finance example runs end to end through `WorkflowEngine::for_tests` and
//!   `InternalMailRelay` for both the permitted level-3 request and the refused level-5 request.
use super::*;
use crate::services::test_support::{
    SCRIPTED_MODEL, ScriptedExchange, ScriptedResponse, scripted_scenario,
};

/// Plan 12 p02 Check 1: every reader of a message's level on both sides of a relayed hop agrees —
/// release, `message_internal_relays`, inbound `messages` stamp, asked run admission ceiling,
/// history `audience_on`, memory `destination_level_on`, and asked desk viewers.
#[tokio::test]
async fn relay_level_integration_every_level_reader_agrees_across_a_relayed_hop() {
    let (f, _, _) = Box::pin(answering_case()).await;
    let p = f.people.role.p();
    let company = f.people.role.company();
    let finance = departments(&f)
        .create(
            scope(&f),
            DepartmentWrite {
                name: "Finance".into(),
                slug: "finance".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let finance_desk = create_unit_desk(&f, finance, "finance-desk", false).await;
    let (finance_agent, _) = create_unit_agent(&f, finance, "finance-handler", false).await;
    // Bind `finance_agent` to answer messages arriving on `finance_desk`.
    let finance_binding: Uuid = {
        let config: Configuration = sqlx::query_as(
            "SELECT c.version_id, c.params, c.resources, c.run_as_user_id \
             FROM principals AS pr \
             JOIN channel_reply_settings AS crs ON crs.company_id=pr.company_id AND crs.principal_id=pr.id \
             JOIN workflow_bindings AS b ON b.company_id=crs.company_id AND b.id=crs.binding_id \
             JOIN workflow_binding_revisions AS c ON c.company_id=b.company_id AND c.binding_id=b.id \
               AND c.revision=b.configuration_revision \
             WHERE pr.company_id=$1 AND pr.agent_id=$2",
        )
        .bind(company.as_uuid())
        .bind(finance_agent)
        .fetch_one(p.pool())
        .await
        .unwrap();
        let service = f.people.role.admission.binding.service();
        let mut req = f.people.role.admission.binding.request(None);
        req.target.binding = WorkflowBindingId::new(Uuid::new_v4());
        req.association = RelatedAssociation::Channel(RelatedChannelId::new(finance_desk));
        req.version = VersionId::new(config.version_id);
        req.params = config.params;
        req.resources = serde_json::from_value(config.resources).unwrap();
        req.run_as = Some(WorkflowActor::authenticated(config.run_as_user_id).unwrap());
        req.message_trigger = Some(MessageTrigger::Any);
        let target = req.target;
        let configured = service.configure(req).await.unwrap();
        service
            .activate(SetBindingActivity {
                target,
                expected: configured.revision,
            })
            .await
            .unwrap();
        target.binding.as_uuid()
    };

    // Finance allows Sales to ask up to level 4.
    set_rule(
        &f,
        finance.as_uuid(),
        f.people.role.department,
        AccessLevel::L4,
    )
    .await;

    // 1. Sender side: prepare thread & verify release evaluator agrees on (content = 3, destination = 4).
    let desk_addr = primary_address(&f, AddressTarget::Desk(finance_desk)).await;
    let (root, _) = Box::pin(settle_root(&f)).await;
    let (source, source_thread) = spoofed_from_department(&f, &desk_addr).await;
    strip_non_agent_thread_principals(&f, source_thread).await;
    let rerun = Box::pin(deliver_rerun(&f, root, source_thread)).await;
    set_run_levels(&f, rerun, AccessLevel::L5, AccessLevel::L3, true).await;

    let release_action = frozen_message_action(
        &f,
        rerun,
        MessageKind::Reply,
        json!({"source_message": source, "content": {"body": "INTEGRATION-HOP-L3-BODY"}}),
    )
    .await;
    {
        let mut tx = p.pool().begin().await.unwrap();
        let release = knowledge_release::evaluate_on(
            &mut tx,
            Some(DOMAIN),
            &release_action,
            knowledge_release::MessageRecipients::Current,
        )
        .await
        .expect("release must permit content 3 within allowance 4");
        assert_eq!(release.content, AccessLevel::L3);
        assert_eq!(release.destination, AccessLevel::L4);
        tx.rollback().await.unwrap();
    }

    // 2. Deliver through the real engine + delivery worker + `InternalMailRelay`.
    let secret = "INTEGRATION-HOP-L3-BODY";
    let delivery = Box::pin(queued_reply_saying(&f, rerun, source, secret)).await;
    let threads = relay_threads(p);
    let smtp = Box::pin(deliver(&f, threads.clone())).await;
    assert!(smtp.sent().is_empty());
    assert_eq!(delivered(&f, delivery).await, "delivered");

    // 3. Relay row + inbound message stamp agree: (3, true, ceiling 5, allowance 4).
    #[derive(sqlx::FromRow)]
    struct HopLevels {
        message_id: Uuid,
        thread_id: Uuid,
        relay_level: i16,
        relay_exact: bool,
        sender_ceiling: i16,
        allowance: Option<i16>,
        msg_level: i16,
        msg_exact: Option<bool>,
    }
    let hop: HopLevels = sqlx::query_as(
        "SELECT relay.message_id, tm.thread_id, relay.content_level::smallint AS relay_level, \
           relay.content_exact AS relay_exact, relay.sender_ceiling::smallint AS sender_ceiling, \
           relay.allowance::smallint AS allowance, msg.access_level::smallint AS msg_level, \
           msg.content_exact AS msg_exact \
         FROM message_internal_relays AS relay \
         JOIN messages AS msg ON msg.company_id=relay.company_id AND msg.id=relay.message_id \
         JOIN thread_messages AS tm ON tm.company_id=msg.company_id AND tm.message_id=msg.id \
         WHERE relay.company_id=$1 AND relay.delivery_id=$2",
    )
    .bind(company.as_uuid())
    .bind(delivery.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(hop.relay_level, 3);
    assert!(hop.relay_exact);
    assert_eq!(hop.sender_ceiling, 5);
    assert_eq!(hop.allowance, Some(4));
    assert_eq!(hop.msg_level, 3);
    assert_eq!(hop.msg_exact, Some(true));

    // 4. Asked desk readers agree: level-2 Finance viewer is restricted; level-3 Finance viewer reads it.
    let (_, low_p, low_viewer) =
        add_member_at_level(&f, "fin-l2@company.test", AccessLevel::L2).await;
    let (_, ok_p, ok_viewer) =
        add_member_at_level(&f, "fin-l3@company.test", AccessLevel::L3).await;
    for principal in [low_p, ok_p] {
        sqlx::query(
            "INSERT INTO channel_principal_grants (company_id, channel_id, principal_id, capability, provenance) \
             VALUES ($1, $2, $3, 'view', 'configured_allowlist')",
        )
        .bind(company.as_uuid())
        .bind(finance_desk)
        .bind(principal.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();
    }
    let read_scope = crate::application::use_cases::thread::ThreadReadScope {
        inbox: crate::application::use_cases::thread::InboxReadScope {
            company_id: company.as_uuid(),
            target: AddressTarget::Desk(finance_desk),
        },
        thread_id: hop.thread_id,
    };
    let low_history = threads
        .get_thread_history(&low_viewer, read_scope)
        .await
        .unwrap();
    assert_eq!(low_history.len(), 1);
    assert!(low_history[0].restricted);
    assert!(!low_history[0].body.contains(secret));

    let ok_history = threads
        .get_thread_history(&ok_viewer, read_scope)
        .await
        .unwrap();
    assert_eq!(ok_history.len(), 1);
    assert!(!ok_history[0].restricted);
    assert!(ok_history[0].body.contains(secret));

    // 5. Asked run admission agrees: ceiling = min(5, 4, 9) = 4, content = 3, exact = true.
    for claim in claims(&f).await {
        process(&f, claim).await;
    }
    let asked_run =
        admitted_from(&f, hop.message_id, WorkflowBindingId::new(finance_binding)).await;
    let (ceiling, content, exact): (i16, i16, bool) = sqlx::query_as(
        "SELECT knowledge_ceiling::smallint, content_level::smallint, content_exact \
         FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(company.as_uuid())
    .bind(asked_run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!((ceiling, content, exact), (4, 3, true));

    // 6. Memory ceiling (`destination_level_on`) and history audience (`audience_on`) both agree on 4.
    let exec_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 ORDER BY activation LIMIT 1",
    )
    .bind(company.as_uuid())
    .bind(asked_run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let scope_action = ActionScope {
        company,
        run: asked_run,
        execution: ExecutionId::new(exec_id),
    };
    {
        let mut tx = p.pool().begin().await.unwrap();
        assert_eq!(
            knowledge::destination_level_on(&mut tx, company, asked_run)
                .await
                .unwrap(),
            AccessLevel::L4
        );
        let conv_id = Uuid::new_v4();
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO agent_history_conversations (company_id, id, agent_id, scope_kind, channel_id, thread_id) \
             VALUES ($1, $2, $3, 'thread', $4, $5)",
        )
        .bind(company.as_uuid())
        .bind(conv_id)
        .bind(finance_agent)
        .bind(finance_desk)
        .bind(hop.thread_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        // Level 3 history exchange succeeds under carried ceiling 4; level 5 refuses with destination 4.
        let prep_l3 = json!({"history": {"content_level": 3}});
        sqlx::query(
            "INSERT INTO agent_history_exchanges \
               (company_id, id, conversation_id, agent_id, revision_id, manifest_id, \
                run_id, execution_id, job_id, position, input_digest, provenance, \
                access_level, content_exact, state, frozen_preparation, preparation_digest) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $2, $8, 1, $9, '{}'::jsonb, \
                3::smallint, true, 'queued', $10, sha256(convert_to($10::text, 'UTF8')))",
        )
        .bind(company.as_uuid())
        .bind(exec_id)
        .bind(conv_id)
        .bind(finance_agent)
        .bind(Uuid::new_v4())
        .bind(Uuid::new_v4())
        .bind(asked_run.as_uuid())
        .bind(Uuid::new_v4())
        .bind(vec![0u8; 32])
        .bind(prep_l3)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("SET LOCAL session_replication_role = origin")
            .execute(&mut *tx)
            .await
            .unwrap();
        agent_history::audience_on(&mut tx, scope_action)
            .await
            .expect("history audience must allow level 3 within carried ceiling 4");

        let prep_l5 = json!({"history": {"content_level": 5}});
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE agent_history_exchanges \
             SET frozen_preparation=$3, preparation_digest=sha256(convert_to($3::text, 'UTF8')) \
             WHERE company_id=$1 AND execution_id=$2",
        )
        .bind(company.as_uuid())
        .bind(exec_id)
        .bind(prep_l5)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("SET LOCAL session_replication_role = origin")
            .execute(&mut *tx)
            .await
            .unwrap();
        let err = agent_history::audience_on(&mut tx, scope_action)
            .await
            .expect_err("history at level 5 must refuse against carried ceiling 4");
        assert!(matches!(
            err,
            AppError::KnowledgeRelease {
                content: AccessLevel::L5,
                destination: AccessLevel::L4
            }
        ));
        tx.rollback().await.unwrap();
    }
}

/// Plan 12 p02 Check 3: the README Sales -> Finance example end to end:
/// - Sales agent working at level 3 writes "Customer 42 is negotiating a 40k deal; prepare the
///   credit file." to Finance's agent under a Finance <- Sales level-3 rule -> delivered via
///   internal relay (zero SMTP), stamped level 3, readable by Finance level-3 viewer (restricted
///   for level-2 viewer), Finance's agent runs through `WorkflowEngine::for_tests` at ceiling 3 /
///   content 3 and completes internally on Finance's side (one-way: zero outbound relay back).
/// - The same message with level-5 detail is refused when the Sales agent sends it through
///   `WorkflowEngine::for_tests`, returning `request.above_level` naming both level 5 and limit 3
///   with zero deliveries queued.
#[tokio::test]
async fn relay_level_integration_readme_sales_to_finance_example_end_to_end() {
    let (f, _, _) = Box::pin(answering_case()).await;
    let p = f.people.role.p();
    let company = f.people.role.company();
    let finance = departments(&f)
        .create(
            scope(&f),
            DepartmentWrite {
                name: "Finance".into(),
                slug: "finance".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let (finance_agent, finance_principal) =
        create_unit_agent(&f, finance, "finance-credit-agent", false).await;

    // Finance's rule lets Sales ask up to level 3.
    set_rule(
        &f,
        finance.as_uuid(),
        f.people.role.department,
        AccessLevel::L3,
    )
    .await;

    let quote_body = "Customer 42 is negotiating a 40k deal; prepare the credit file.";
    let (q, rerun_l3, _) = Box::pin(queued_at_level(
        &f,
        AddressTarget::Principal(finance_principal),
        AccessLevel::L5,
        AccessLevel::L3,
        true,
        quote_body,
    ))
    .await;
    // `queued_reply_saying` stops its engine as soon as the delivery is queued; park `rerun_l3`'s
    // remaining task so later `WorkflowEngine::for_tests` sessions drive only `finance_run` and `rerun_l5`.
    sqlx::query(
        "UPDATE background_tasks SET run_at=clock_timestamp() + interval '1 hour' \
         WHERE company_id=$1 AND workflow_execution_id IN ( \
           SELECT id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 \
         )",
    )
    .bind(company.as_uuid())
    .bind(rerun_l3.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();

    // 1. Level-3 Sales message arrives on Finance's side via internal relay (never SMTP), stamped 3.
    let threads = relay_threads(p);
    let smtp = Box::pin(deliver(q.case, threads.clone())).await;
    assert!(smtp.sent().is_empty(), "internal relay never uses SMTP");
    assert_eq!(delivered(q.case, q.delivery).await, "delivered");

    let (relayed_msg, relayed_thread, msg_level, allowance): (Uuid, Uuid, i16, Option<i16>) =
        sqlx::query_as(
            "SELECT relay.message_id, tm.thread_id, msg.access_level::smallint, \
               relay.allowance::smallint \
             FROM message_internal_relays AS relay \
             JOIN messages AS msg ON msg.company_id=relay.company_id AND msg.id=relay.message_id \
             JOIN thread_messages AS tm ON tm.company_id=msg.company_id AND tm.message_id=msg.id \
             WHERE relay.company_id=$1 AND relay.delivery_id=$2",
        )
        .bind(company.as_uuid())
        .bind(q.delivery.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert_eq!(msg_level, 3);
    assert_eq!(allowance, Some(3));

    // Finance's agent receives the message and admits a run at ceiling 3, content 3.
    let finance_binding: Uuid = sqlx::query_scalar(
        "SELECT binding_id FROM channel_reply_settings WHERE company_id=$1 AND principal_id=$2",
    )
    .bind(company.as_uuid())
    .bind(finance_principal.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    for claim in claims(q.case).await {
        process(q.case, claim).await;
    }
    let finance_run =
        admitted_from(q.case, relayed_msg, WorkflowBindingId::new(finance_binding)).await;
    let (fin_ceiling, fin_content, fin_exact): (i16, i16, bool) = sqlx::query_as(
        "SELECT knowledge_ceiling::smallint, content_level::smallint, content_exact \
         FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(company.as_uuid())
    .bind(finance_run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!((fin_ceiling, fin_content, fin_exact), (3, 3, true));

    // Memory ceiling on Finance's run stays at level 3 (not dropped to 0).
    {
        let mut tx = p.pool().begin().await.unwrap();
        assert_eq!(
            knowledge::destination_level_on(&mut tx, company, finance_run)
                .await
                .unwrap(),
            AccessLevel::L3
        );
        tx.rollback().await.unwrap();
    }

    // Drive Finance's agent run to completion through `WorkflowEngine::for_tests`!
    let deliveries_before_finance: i64 =
        sqlx::query_scalar("SELECT count(*) FROM message_deliveries WHERE company_id=$1")
            .bind(company.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    let finance_llm = scripted_llm(vec![
        LlmTurn::tool_call(
            "message__reply",
            json!({
                "source_message": relayed_msg,
                "content": {"body": "Credit file prepared inside Finance for Customer 42 (40k deal)."}
            }),
        ),
        LlmTurn::text(r#"{"body":"Credit file prepared inside Finance."}"#),
    ])
    .await;
    register_scripted_agent_base_url(finance_agent, &finance_llm.base_url);
    {
        let engine = crate::infra::workflow::WorkflowEngine::for_tests(p.clone());
        let stop = CancellationToken::new();
        let handles = engine.spawn(&stop);
        let state = tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                let state: String = sqlx::query_scalar(
                    "SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2",
                )
                .bind(company.as_uuid())
                .bind(finance_run.as_uuid())
                .fetch_one(p.pool())
                .await
                .unwrap();
                if matches!(state.as_str(), "succeeded" | "failed" | "cancelled") {
                    return state;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("Finance agent run must finish");
        stop.cancel();
        for (_, handle) in handles {
            let _ = handle.await;
        }
        assert_eq!(state, "succeeded");
    }
    finance_llm.finish().await.unwrap();

    // One-way invariant: Finance's agent posted its internal credit-file note at level 3 and
    // queued ZERO outbound deliveries back to Sales.
    let deliveries_after_finance: i64 =
        sqlx::query_scalar("SELECT count(*) FROM message_deliveries WHERE company_id=$1")
            .bind(company.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(
        deliveries_after_finance, deliveries_before_finance,
        "relayed hop stays one-way: Finance reply must stay internal with zero outbound delivery"
    );
    let finance_reply_level: i16 = sqlx::query_scalar(
        "SELECT m.access_level::smallint FROM thread_messages AS tm \
         JOIN messages AS m ON m.company_id=tm.company_id AND m.id=tm.message_id \
         WHERE tm.company_id=$1 AND tm.thread_id=$2 AND m.id <> $3 \
         ORDER BY m.created_at DESC LIMIT 1",
    )
    .bind(company.as_uuid())
    .bind(relayed_thread)
    .bind(relayed_msg)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(finance_reply_level, 3);

    // 2. Now a Sales agent working at level 5 tries to send to Finance's agent (under the same
    //    Finance <- Sales level-3 rule) through `WorkflowEngine::for_tests`. `message__reply` must
    //    refuse with `request.above_level` naming both 5 and 3, queueing zero deliveries.
    let (f5, _, _) = Box::pin(answering_case()).await;
    let p5 = f5.people.role.p();
    let company5 = f5.people.role.company();
    let finance5 = departments(&f5)
        .create(
            scope(&f5),
            DepartmentWrite {
                name: "Finance".into(),
                slug: "finance".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let (_, finance5_principal) =
        create_unit_agent(&f5, finance5, "finance-credit-agent", false).await;
    set_rule(
        &f5,
        finance5.as_uuid(),
        f5.people.role.department,
        AccessLevel::L3,
    )
    .await;
    let (root5, _) = Box::pin(settle_root(&f5)).await;
    let finance5_addr = primary_address(&f5, AddressTarget::Principal(finance5_principal)).await;
    let (source_l5, thread_l5) = spoofed_from_department(&f5, &finance5_addr).await;
    strip_non_agent_thread_principals(&f5, thread_l5).await;
    let rerun_l5 = Box::pin(deliver_rerun_unique(&f5, root5, thread_l5)).await;
    set_run_levels(&f5, rerun_l5, AccessLevel::L5, AccessLevel::L5, true).await;

    let deliveries_before_l5: i64 =
        sqlx::query_scalar("SELECT count(*) FROM message_deliveries WHERE company_id=$1")
            .bind(company5.as_uuid())
            .fetch_one(p5.pool())
            .await
            .unwrap();

    let tool_body = LlmTurn::tool_call(
        "message__reply",
        json!({
            "source_message": source_l5,
            "content": {"body": "LEVEL-5-BOARD-ACQUISITION-DETAIL"}
        }),
    )
    .into_body(0);
    let final_body = LlmTurn::text(r#"{"body":"Could not relay level-5 detail."}"#).into_body(1);
    let sales_l5_llm = scripted_scenario(vec![
        ScriptedExchange::new(
            |req| {
                if req.body["model"] != SCRIPTED_MODEL {
                    return Err("wrong model");
                }
                Ok(())
            },
            ScriptedResponse::json_body(tool_body),
        ),
        ScriptedExchange::new(
            |req| {
                let tool_msgs: Vec<String> = req.body["messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|m| m["role"] == "tool")
                    .map(|m| m["content"].to_string())
                    .collect();
                let joined = tool_msgs.join("\n");
                if !joined.contains("request.above_level") {
                    return Err("expected request.above_level tool error in second LLM turn");
                }
                if !joined.contains("level 5") || !joined.contains("level 3") {
                    return Err("expected both level 5 and level 3 named in refusal");
                }
                if joined.contains("LEVEL-5-BOARD-ACQUISITION-DETAIL") {
                    return Err("tool error leaked secret message body");
                }
                Ok(())
            },
            ScriptedResponse::json_body(final_body),
        ),
    ])
    .await;
    register_scripted_agent_base_url(f5.created.agent.id, &sales_l5_llm.base_url);
    {
        let engine = crate::infra::workflow::WorkflowEngine::for_tests(p5.clone());
        let stop = CancellationToken::new();
        let handles = engine.spawn(&stop);
        let state = tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                let state: String = sqlx::query_scalar(
                    "SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2",
                )
                .bind(company5.as_uuid())
                .bind(rerun_l5.as_uuid())
                .fetch_one(p5.pool())
                .await
                .unwrap();
                if matches!(state.as_str(), "succeeded" | "failed" | "cancelled") {
                    return state;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("Sales level-5 run must finish");
        stop.cancel();
        for (_, handle) in handles {
            let _ = handle.await;
        }
        assert!(
            matches!(state.as_str(), "succeeded" | "failed"),
            "unexpected state {state}"
        );
    }
    sales_l5_llm.finish().await.unwrap();

    let deliveries_after_l5: i64 =
        sqlx::query_scalar("SELECT count(*) FROM message_deliveries WHERE company_id=$1")
            .bind(company5.as_uuid())
            .fetch_one(p5.pool())
            .await
            .unwrap();
    assert_eq!(
        deliveries_after_l5, deliveries_before_l5,
        "level-5 send above level-3 rule must queue zero deliveries"
    );
}
