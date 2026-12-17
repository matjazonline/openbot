//! Plan 12 (`12R-P01`): `relay_level_carry_` and `relay_level_run_` tests.
use super::*;

/// 01B.1–01B.3: real delivery worker + `InternalMailRelay` carries `content_level`, `content_exact`
/// (verified for both `true` and `false`), `sender_ceiling`, and `allowance` on
/// `message_internal_relays`, stamps inbound `messages.access_level` and `content_exact`, and
/// restricts lower-cleared desk viewers to the restricted placeholder.
#[tokio::test]
async fn relay_level_carry_stamps_relayed_copy_records_exactness_and_restricts_lower_viewer() {
    for exact in [true, false] {
        let (f, _, _) = Box::pin(answering_case()).await;
        let p = f.people.role.p();
        let company = f.people.role.company().as_uuid();
        let other_unit = departments(&f)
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
        let finance_desk = create_unit_desk(&f, other_unit, "finance-carry", false).await;
        set_rule(
            &f,
            other_unit.as_uuid(),
            f.people.role.department,
            AccessLevel::L4,
        )
        .await;

        let secret = "SECRET-DEAL-40K-TERM-SHEET";
        let (q, _, _) = Box::pin(queued_at_level(
            &f,
            AddressTarget::Desk(finance_desk),
            AccessLevel::L5,
            AccessLevel::L3,
            exact,
            secret,
        ))
        .await;
        let threads = relay_threads(p);
        let smtp = Box::pin(deliver(q.case, threads.clone())).await;
        assert!(smtp.sent().is_empty(), "internal relay never reaches SMTP");
        assert_eq!(delivered(q.case, q.delivery).await, "delivered");

        #[derive(sqlx::FromRow)]
        struct CarriedRow {
            thread_id: Uuid,
            relay_level: i16,
            relay_exact: bool,
            sender_ceiling: i16,
            allowance: Option<i16>,
            msg_level: i16,
            msg_exact: Option<bool>,
        }
        let carried: CarriedRow = sqlx::query_as(
            "SELECT tm.thread_id, relay.content_level::smallint AS relay_level, \
               relay.content_exact AS relay_exact, relay.sender_ceiling::smallint AS sender_ceiling, \
               relay.allowance::smallint AS allowance, msg.access_level::smallint AS msg_level, \
               msg.content_exact AS msg_exact \
             FROM message_internal_relays AS relay \
             JOIN messages AS msg ON msg.company_id=relay.company_id AND msg.id=relay.message_id \
             JOIN thread_messages AS tm ON tm.company_id=msg.company_id AND tm.message_id=msg.id \
             WHERE relay.company_id=$1 AND relay.delivery_id=$2",
        )
        .bind(company)
        .bind(q.delivery.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();

        assert_eq!(carried.relay_level, 3);
        assert_eq!(carried.relay_exact, exact);
        assert_eq!(carried.sender_ceiling, 5);
        assert_eq!(carried.allowance, Some(4));
        assert_eq!(carried.msg_level, 3);
        assert_eq!(carried.msg_exact, Some(exact));

        // Grant two people view access on `finance_desk`: one at level 2 (below 3), one at level 3.
        let (_, low_p, low_viewer) =
            add_member_at_level(&f, "low-viewer@company.test", AccessLevel::L2).await;
        let (_, ok_p, ok_viewer) =
            add_member_at_level(&f, "ok-viewer@company.test", AccessLevel::L3).await;
        for principal in [low_p, ok_p] {
            sqlx::query(
                "INSERT INTO channel_principal_grants (company_id, channel_id, principal_id, capability, provenance) \
                 VALUES ($1, $2, $3, 'view', 'configured_allowlist')",
            )
            .bind(company)
            .bind(finance_desk)
            .bind(principal.as_uuid())
            .execute(p.pool())
            .await
            .unwrap();
        }
        let read_scope = crate::application::use_cases::thread::ThreadReadScope {
            inbox: crate::application::use_cases::thread::InboxReadScope {
                company_id: company,
                target: AddressTarget::Desk(finance_desk),
            },
            thread_id: carried.thread_id,
        };
        let low_history = threads
            .get_thread_history(&low_viewer, read_scope)
            .await
            .unwrap();
        assert_eq!(low_history.len(), 1, "expected 1 relayed message in thread");
        let low_msg = &low_history[0];
        assert!(
            low_msg.restricted,
            "level-2 viewer must see restricted copy"
        );
        assert!(!low_msg.body.contains(secret));

        let ok_history = threads
            .get_thread_history(&ok_viewer, read_scope)
            .await
            .unwrap();
        assert_eq!(ok_history.len(), 1, "expected 1 relayed message in thread");
        let ok_msg = &ok_history[0];
        assert!(!ok_msg.restricted, "level-3 viewer reads level-3 relay");
        assert!(ok_msg.body.contains(secret));
    }
}

/// 01B.2 + 01B.4: SQL row guard refuses forged `content_level`, `content_exact`, `sender_ceiling`,
/// or mismatched inbound `messages.access_level`; table CHECK refuses `content_level > min(ceiling, allowance)`;
/// deferred target guard refuses forged `allowance` higher than live rule.
#[tokio::test]
async fn relay_level_carry_row_and_target_guards_reject_forged_levels_and_allowance() {
    let (f, _, _) = Box::pin(answering_case()).await;
    let p = f.people.role.p();
    let company = f.people.role.company().as_uuid();
    let other_unit = departments(&f)
        .create(
            scope(&f),
            DepartmentWrite {
                name: "Risk".into(),
                slug: "risk".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let risk_desk = create_unit_desk(&f, other_unit, "risk-desk", false).await;
    set_rule(
        &f,
        other_unit.as_uuid(),
        f.people.role.department,
        AccessLevel::L4,
    )
    .await;

    let (q, _, _) = Box::pin(queued_at_level(
        &f,
        AddressTarget::Desk(risk_desk),
        AccessLevel::L5,
        AccessLevel::L3,
        true,
        "Risk check",
    ))
    .await;
    let smtp = Box::pin(deliver(q.case, relay_threads(p))).await;
    assert!(smtp.sent().is_empty());
    assert_eq!(delivered(q.case, q.delivery).await, "delivered");

    #[derive(sqlx::FromRow, Clone)]
    struct StoredRelay {
        message_id: Uuid,
        delivery_id: Uuid,
        part_index: i32,
        source_channel_id: Option<Uuid>,
        source_principal_id: Option<Uuid>,
        sender_principal_id: Option<Uuid>,
        asking_unit_id: Option<Uuid>,
        content_level: Option<i16>,
        content_exact: Option<bool>,
        sender_ceiling: Option<i16>,
        allowance: Option<i16>,
    }
    let row: StoredRelay = sqlx::query_as(
        "SELECT message_id, delivery_id, part_index, source_channel_id, source_principal_id, \
           sender_principal_id, asking_unit_id, content_level::smallint, content_exact, \
           sender_ceiling::smallint, allowance::smallint \
         FROM message_internal_relays WHERE company_id=$1 AND delivery_id=$2",
    )
    .bind(company)
    .bind(q.delivery.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();

    let try_insert = |candidate: StoredRelay, mutate_msg_level: Option<i16>| {
        let pool = p.pool().clone();
        async move {
            let mut tx = pool.begin().await.unwrap();
            sqlx::query("SET LOCAL session_replication_role = replica")
                .execute(&mut *tx)
                .await
                .unwrap();
            sqlx::query(
                "DELETE FROM message_internal_relays WHERE company_id=$1 AND message_id=$2",
            )
            .bind(company)
            .bind(candidate.message_id)
            .execute(&mut *tx)
            .await
            .unwrap();
            if let Some(level) = mutate_msg_level {
                sqlx::query(
                    "UPDATE messages SET access_level=$3::smallint WHERE company_id=$1 AND id=$2",
                )
                .bind(company)
                .bind(candidate.message_id)
                .bind(level)
                .execute(&mut *tx)
                .await
                .unwrap();
            }
            sqlx::query("SET LOCAL session_replication_role = origin")
                .execute(&mut *tx)
                .await
                .unwrap();
            let err = sqlx::query(
                "INSERT INTO message_internal_relays (company_id, message_id, delivery_id, part_index, \
                   source_channel_id, source_principal_id, sender_principal_id, asking_unit_id, \
                   content_level, content_exact, sender_ceiling, allowance) \
                 VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9::smallint,$10,$11::smallint,$12::smallint)",
            )
            .bind(company)
            .bind(candidate.message_id)
            .bind(candidate.delivery_id)
            .bind(candidate.part_index)
            .bind(candidate.source_channel_id)
            .bind(candidate.source_principal_id)
            .bind(candidate.sender_principal_id)
            .bind(candidate.asking_unit_id)
            .bind(candidate.content_level)
            .bind(candidate.content_exact)
            .bind(candidate.sender_ceiling)
            .bind(candidate.allowance)
            .execute(&mut *tx)
            .await
            .unwrap_err();
            let constraint = err
                .as_database_error()
                .and_then(|db| db.constraint())
                .map(str::to_string);
            tx.rollback().await.unwrap();
            constraint
        }
    };

    // Forged content_level (2 instead of 3) -> row guard.
    let mut bad_level = row.clone();
    bad_level.content_level = Some(2);
    assert_eq!(
        try_insert(bad_level, None).await.as_deref(),
        Some("message_internal_relay_guard")
    );

    // Forged content_exact (false instead of true) -> row guard.
    let mut bad_exact = row.clone();
    bad_exact.content_exact = Some(false);
    assert_eq!(
        try_insert(bad_exact, None).await.as_deref(),
        Some("message_internal_relay_guard")
    );

    // Forged sender_ceiling (9 instead of 5) -> row guard.
    let mut bad_ceiling = row.clone();
    bad_ceiling.sender_ceiling = Some(9);
    assert_eq!(
        try_insert(bad_ceiling, None).await.as_deref(),
        Some("message_internal_relay_guard")
    );

    // Inbound messages.access_level disagrees with source (0 instead of 3) -> row guard.
    assert_eq!(
        try_insert(row.clone(), Some(0)).await.as_deref(),
        Some("message_internal_relay_guard")
    );

    // Table CHECK: content_level (3) > allowance (2) refused at INSERT.
    let mut above_allowance = row.clone();
    above_allowance.allowance = Some(2);
    let check_constraint = try_insert(above_allowance, None).await;
    assert!(
        check_constraint
            .as_deref()
            .is_some_and(|c| c.starts_with("message_internal_relays_check")),
        "expected table check constraint, got {check_constraint:?}"
    );

    // Deferred target guard: forged higher allowance (9 instead of live 4) refused at COMMIT!
    {
        let mut tx = p.pool().begin().await.unwrap();
        sqlx::query(
            "CREATE TEMP TABLE hop ON COMMIT DROP AS SELECT * FROM thread_messages \
             WHERE company_id=$1 AND message_id=$2",
        )
        .bind(company)
        .bind(row.message_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("DELETE FROM thread_messages WHERE company_id=$1 AND message_id=$2")
            .bind(company)
            .bind(row.message_id)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "UPDATE message_internal_relays SET allowance=9::smallint \
             WHERE company_id=$1 AND message_id=$2",
        )
        .bind(company)
        .bind(row.message_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("SET LOCAL session_replication_role = origin")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO thread_messages SELECT * FROM hop")
            .execute(&mut *tx)
            .await
            .unwrap();
        let failed = tx.commit().await.unwrap_err();
        assert_eq!(
            failed.as_database_error().and_then(|db| db.constraint()),
            Some("message_internal_relay_target_guard"),
            "{failed}"
        );
    }

    // Forging an agent relay as a system relay (`sender_principal_id IS NULL`) is refused by the
    // row guard, and the table CHECK also refuses any NULL-sender row carrying non-null level columns.
    let mut bad_system = row.clone();
    bad_system.sender_principal_id = None;
    bad_system.asking_unit_id = None;
    assert_eq!(
        try_insert(bad_system.clone(), None).await.as_deref(),
        Some("message_internal_relay_guard")
    );
    {
        let mut tx = p.pool().begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("DELETE FROM message_internal_relays WHERE company_id=$1 AND message_id=$2")
            .bind(company)
            .bind(bad_system.message_id)
            .execute(&mut *tx)
            .await
            .unwrap();
        let err = sqlx::query(
            "INSERT INTO message_internal_relays (company_id, message_id, delivery_id, part_index, \
               source_channel_id, source_principal_id, sender_principal_id, asking_unit_id, \
               content_level, content_exact, sender_ceiling, allowance) \
             VALUES ($1,$2,$3,$4,$5,$6,NULL,NULL,$7::smallint,$8,$9::smallint,$10::smallint)",
        )
        .bind(company)
        .bind(bad_system.message_id)
        .bind(bad_system.delivery_id)
        .bind(bad_system.part_index)
        .bind(bad_system.source_channel_id)
        .bind(bad_system.source_principal_id)
        .bind(bad_system.content_level)
        .bind(bad_system.content_exact)
        .bind(bad_system.sender_ceiling)
        .bind(bad_system.allowance)
        .execute(&mut *tx)
        .await
        .unwrap_err();
        let constraint = err
            .as_database_error()
            .and_then(|db| db.constraint())
            .map(str::to_string);
        assert!(
            constraint
                .as_deref()
                .is_some_and(|c| c.starts_with("message_internal_relays_check")),
            "expected table CHECK on system relay with non-null carried level, got {constraint:?}"
        );
        tx.rollback().await.unwrap();
    }
}

/// 01C.1–01C.3: asked run admits at `min(sender_ceiling, allowance, run_as)` with carried
/// `content_level` and `content_exact`; history `audience_on` and memory `destination_level_on`
/// (including a static child run) follow the carried ceiling on an agent-only thread and drop
/// when a lower-cleared human joins the thread.
#[tokio::test]
async fn relay_level_run_asked_admission_history_memory_and_child_follow_carried_ceiling() {
    let (f, _, _) = Box::pin(answering_case()).await;
    let p = f.people.role.p();
    let company = f.people.role.company();
    let other_unit = departments(&f)
        .create(
            scope(&f),
            DepartmentWrite {
                name: "Credit".into(),
                slug: "credit".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let (credit_agent, credit_principal) =
        create_unit_agent(&f, other_unit, "credit-agent", false).await;
    set_rule(
        &f,
        other_unit.as_uuid(),
        f.people.role.department,
        AccessLevel::L4,
    )
    .await;

    let (q, _, _) = Box::pin(queued_at_level(
        &f,
        AddressTarget::Principal(credit_principal),
        AccessLevel::L5,
        AccessLevel::L3,
        false,
        "Prepare credit file for Customer 42",
    ))
    .await;
    let smtp = Box::pin(deliver(q.case, relay_threads(p))).await;
    assert!(smtp.sent().is_empty());
    assert_eq!(delivered(q.case, q.delivery).await, "delivered");

    let (relayed_msg, relayed_thread): (Uuid, Uuid) = sqlx::query_as(
        "SELECT relay.message_id, tm.thread_id FROM message_internal_relays AS relay \
         JOIN thread_messages AS tm ON tm.company_id=relay.company_id AND tm.message_id=relay.message_id \
         WHERE relay.company_id=$1 AND relay.delivery_id=$2",
    )
    .bind(company.as_uuid())
    .bind(q.delivery.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();

    // The credit agent's binding `run_as` is the owner (level 9), so ceiling = min(5, 4, 9) = 4.
    let binding: Uuid = sqlx::query_scalar(
        "SELECT binding_id FROM channel_reply_settings WHERE company_id=$1 AND principal_id=$2",
    )
    .bind(company.as_uuid())
    .bind(credit_principal.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();

    for claim in claims(q.case).await {
        process(q.case, claim).await;
    }
    let asked_run = admitted_from(q.case, relayed_msg, WorkflowBindingId::new(binding)).await;

    let (ceiling, content, exact): (i16, i16, bool) = sqlx::query_as(
        "SELECT knowledge_ceiling::smallint, content_level::smallint, content_exact \
         FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(company.as_uuid())
    .bind(asked_run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        ceiling, 4,
        "min(sender_ceiling 5, allowance 4, run_as 9) = 4"
    );
    assert_eq!(content, 3);
    assert!(!exact, "inexact source bit must carry into asked run");

    // Memory destination level on the asked run stays at 4 (not dropped to 0 on agent-only thread).
    {
        let mut tx = p.pool().begin().await.unwrap();
        let dest = knowledge::destination_level_on(&mut tx, company, asked_run)
            .await
            .unwrap();
        assert_eq!(dest, AccessLevel::L4);
        tx.rollback().await.unwrap();
    }

    // History `audience_on` on a `scope_kind = 'thread'` exchange with `frozen_level = 3` succeeds!
    let exec_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_executions WHERE company_id=$1 AND run_id=$2 ORDER BY activation LIMIT 1",
    )
    .bind(company.as_uuid())
    .bind(asked_run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let conversation_id = Uuid::new_v4();
    let scope_action = ActionScope {
        company,
        run: asked_run,
        execution: ExecutionId::new(exec_id),
    };
    {
        let mut tx = p.pool().begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO agent_history_conversations (company_id, id, agent_id, scope_kind, principal_id, thread_id) \
             VALUES ($1, $2, $3, 'thread', $4, $5)",
        )
        .bind(company.as_uuid())
        .bind(conversation_id)
        .bind(credit_agent)
        .bind(credit_principal.as_uuid())
        .bind(relayed_thread)
        .execute(&mut *tx)
        .await
        .unwrap();
        let frozen_prep = json!({"history": {"content_level": 3}});
        sqlx::query(
            "INSERT INTO agent_history_exchanges \
               (company_id, id, conversation_id, agent_id, revision_id, manifest_id, \
                run_id, execution_id, job_id, position, input_digest, provenance, \
                access_level, content_exact, state, frozen_preparation, preparation_digest) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $2, $8, 1, $9, '{}'::jsonb, \
                3::smallint, false, 'queued', $10, sha256(convert_to($10::text, 'UTF8')))",
        )
        .bind(company.as_uuid())
        .bind(exec_id)
        .bind(conversation_id)
        .bind(credit_agent)
        .bind(Uuid::new_v4())
        .bind(Uuid::new_v4())
        .bind(asked_run.as_uuid())
        .bind(Uuid::new_v4())
        .bind(vec![0u8; 32])
        .bind(frozen_prep)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("SET LOCAL session_replication_role = origin")
            .execute(&mut *tx)
            .await
            .unwrap();

        // Agent-only thread: `audience_on` sees destination L4 >= content L3 -> Ok!
        agent_history::audience_on(&mut tx, scope_action)
            .await
            .expect("asked relay run history must stay at carried ceiling 4");

        // Static child run of the asked run also inherits the relay-backed ceiling!
        let child_run = Uuid::new_v4();
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO workflow_runs ( \
               company_id, id, binding_id, binding_revision, workflow_id, version_id, \
               channel_id, principal_id, thread_id, actor_id, trigger_id, correlation_id, \
               bundle_digest, input, params, resources, max_steps, max_context_bytes, deadline, \
               parent_run_id, parent_execution_id, knowledge_ceiling, content_level, content_exact, \
               lineage_root_run_id \
             ) SELECT company_id, $3, binding_id, binding_revision, workflow_id, version_id, \
               channel_id, principal_id, thread_id, actor_id, trigger_id, correlation_id, \
               bundle_digest, input, params, resources, max_steps, max_context_bytes, deadline, \
               id, $4, knowledge_ceiling, content_level, content_exact, \
               lineage_root_run_id \
             FROM workflow_runs WHERE company_id=$1 AND id=$2",
        )
        .bind(company.as_uuid())
        .bind(asked_run.as_uuid())
        .bind(child_run)
        .bind(exec_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("SET LOCAL session_replication_role = origin")
            .execute(&mut *tx)
            .await
            .unwrap();
        let child_dest = knowledge::destination_level_on(&mut tx, company, RunId::new(child_run))
            .await
            .unwrap();
        assert_eq!(child_dest, AccessLevel::L4);

        // Now add a level-2 person to the thread: BOTH memory destination AND history audience drop to L2!
        let (_, low_person, _) =
            add_member_at_level(&f, "lower-joiner@company.test", AccessLevel::L2).await;
        sqlx::query(
            "INSERT INTO thread_principals (company_id, channel_id, thread_id, principal_id, role, target_principal_id) \
             VALUES ($1, NULL, $2, $3, 'participant', $4)",
        )
        .bind(company.as_uuid())
        .bind(relayed_thread)
        .bind(low_person.as_uuid())
        .bind(credit_principal.as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
        assert_eq!(
            knowledge::destination_level_on(&mut tx, company, asked_run)
                .await
                .unwrap(),
            AccessLevel::L2
        );
        let history_err = agent_history::audience_on(&mut tx, scope_action)
            .await
            .expect_err("lower human joining thread must refuse history above L2");
        assert!(matches!(
            history_err,
            AppError::KnowledgeRelease {
                content: AccessLevel::L3,
                destination: AccessLevel::L2
            }
        ));
        tx.rollback().await.unwrap();
    }
}

/// 01C.1: when the asked binding's `run_as` clearance is below the relayed message's carried level,
/// admission refuses permanently with `request.above_level` (not `knowledge.trigger_above_ceiling`
/// and not retried).
#[tokio::test]
async fn relay_level_run_low_run_as_refuses_admission_with_request_above_level() {
    let (f, _, _) = Box::pin(answering_case()).await;
    let p = f.people.role.p();
    let company = f.people.role.company();
    let other_unit = departments(&f)
        .create(
            scope(&f),
            DepartmentWrite {
                name: "Compliance".into(),
                slug: "compliance".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    // Create the compliance agent as a level-2 Admin so its binding's `run_as` has level 2.
    let low_admin = p
        .create_user(
            &Uuid::new_v4().simple().to_string(),
            "low-run-as@company.test",
            "hash",
        )
        .await
        .unwrap();
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(low_admin.id)
        .execute(p.pool())
        .await
        .unwrap();
    crate::adapters::persistence::test_support::insert_root_member(
        p.pool(),
        company,
        low_admin.id,
        CompanyAccessRole::Admin,
        AccessLevel::L2,
    )
    .await;
    let (_, compliance_principal) = create_unit_agent_as(
        &f,
        WorkflowActor::authenticated(low_admin.id).unwrap(),
        other_unit,
        "compliance-agent",
        false,
    )
    .await;
    set_rule(
        &f,
        other_unit.as_uuid(),
        f.people.role.department,
        AccessLevel::L4,
    )
    .await;
    let binding: Uuid = sqlx::query_scalar(
        "SELECT binding_id FROM channel_reply_settings WHERE company_id=$1 AND principal_id=$2",
    )
    .bind(company.as_uuid())
    .bind(compliance_principal.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();

    let (q, _, _) = Box::pin(queued_at_level(
        &f,
        AddressTarget::Principal(compliance_principal),
        AccessLevel::L5,
        AccessLevel::L3,
        true,
        "Level 3 compliance data",
    ))
    .await;
    let smtp = Box::pin(deliver(q.case, relay_threads(p))).await;
    assert!(smtp.sent().is_empty());
    assert_eq!(delivered(q.case, q.delivery).await, "delivered");

    let relayed_msg: Uuid = sqlx::query_scalar(
        "SELECT message_id FROM message_internal_relays WHERE company_id=$1 AND delivery_id=$2",
    )
    .bind(company.as_uuid())
    .bind(q.delivery.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();

    for claim in claims(q.case).await {
        process(q.case, claim).await;
    }

    let runs: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_runs WHERE company_id=$1 AND principal_id=$2",
    )
    .bind(company.as_uuid())
    .bind(compliance_principal.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(runs, 0, "low run_as must not admit a run for level-3 relay");

    let outcome: (String, Option<String>) = sqlx::query_as(
        "SELECT b.outcome, b.reason FROM workflow_message_intent_bindings AS b \
         JOIN workflow_message_intents AS i ON i.company_id=b.company_id AND i.id=b.intent_id \
         WHERE b.company_id=$1 AND i.message_id=$2 AND b.binding_id=$3",
    )
    .bind(company.as_uuid())
    .bind(relayed_msg)
    .bind(binding)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(outcome.0, "refused");
    assert_eq!(outcome.1.as_deref(), Some("request.above_level"));
}

/// Same-unit agents exchange content above level 0 without any explicit request rule.
#[tokio::test]
async fn relay_level_run_same_unit_agents_exchange_content_above_zero_without_a_rule() {
    let (f, _, _) = Box::pin(answering_case()).await;
    let p = f.people.role.p();
    let company = f.people.role.company();
    let (_, sibling_principal) =
        create_unit_agent(&f, f.people.role.department, "same-unit-sibling", false).await;

    let rule_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM unit_request_rules WHERE company_id=$1")
            .bind(company.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(rule_count, 0);

    let (q, _, _) = Box::pin(queued_at_level(
        &f,
        AddressTarget::Principal(sibling_principal),
        AccessLevel::L5,
        AccessLevel::L3,
        true,
        "Internal team brief at level 3",
    ))
    .await;
    let smtp = Box::pin(deliver(q.case, relay_threads(p))).await;
    assert!(smtp.sent().is_empty());
    assert_eq!(delivered(q.case, q.delivery).await, "delivered");

    let (relayed_msg, allowance): (Uuid, Option<i16>) = sqlx::query_as(
        "SELECT message_id, allowance::smallint FROM message_internal_relays \
         WHERE company_id=$1 AND delivery_id=$2",
    )
    .bind(company.as_uuid())
    .bind(q.delivery.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        allowance,
        Some(9),
        "same-unit allowance is 9 without a rule"
    );

    let binding: Uuid = sqlx::query_scalar(
        "SELECT binding_id FROM channel_reply_settings WHERE company_id=$1 AND principal_id=$2",
    )
    .bind(company.as_uuid())
    .bind(sibling_principal.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    for claim in claims(q.case).await {
        process(q.case, claim).await;
    }
    let sibling_run = admitted_from(q.case, relayed_msg, WorkflowBindingId::new(binding)).await;
    let (ceiling, content): (i16, i16) = sqlx::query_as(
        "SELECT knowledge_ceiling::smallint, content_level::smallint \
         FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(company.as_uuid())
    .bind(sibling_run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!((ceiling, content), (5, 3));
}
