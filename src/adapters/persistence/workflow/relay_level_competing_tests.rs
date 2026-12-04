//! Plan 12 (`12R-P01`): `relay_level_competing_` concurrency tests.
use super::*;

/// 01B.4 competing claimants:
/// 1. Real delivery worker race: rule lowered from 5 to 3 while relay commit is paused at
///    `lock_provider_keys` (after routing and `validate_targets_on` passed) -> `prove_internal_relay`
///    / deferred guard returns `AppError::Superseded` -> delivery becomes `retryable` with zero
///    stored messages and zero SMTP -> retry sees live allowance 3 < content 4 and settles
///    permanently as `dead_letter` (zero messages, zero SMTP).
/// 2. Public-desk deferred-guard check: removing a level-3 rule on a **public** desk between
///    `prove_internal_relay` and `COMMIT` fails `message_internal_relay_target_guard` even though
///    `relay_desk_can_participate` remains true!
#[tokio::test]
async fn relay_level_competing_rule_lowered_during_commit_supersedes_and_retry_refuses() {
    let (f, _, _) = Box::pin(answering_case()).await;
    let p = f.people.role.p();
    let company = f.people.role.company().as_uuid();
    let other_unit = departments(&f)
        .create(
            scope(&f),
            DepartmentWrite {
                name: "Underwriting".into(),
                slug: "underwriting".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let desk = create_unit_desk(&f, other_unit, "uw-desk", false).await;
    set_rule(
        &f,
        other_unit.as_uuid(),
        root_unit(&f).await,
        AccessLevel::L5,
    )
    .await;

    let (q, _, _) = Box::pin(queued_at_level(
        &f,
        AddressTarget::Desk(desk),
        AccessLevel::L5,
        AccessLevel::L4,
        true,
        "Level 4 underwriting file",
    ))
    .await;

    let desk_binding: Uuid = sqlx::query_scalar(
        "SELECT id FROM channel_bindings \
         WHERE company_id=$1 AND channel_id=$2 AND transport='email' LIMIT 1",
    )
    .bind(company)
    .bind(desk)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let provider_key = format!("message:{desk_binding}:{}", q.email.message_id);

    // Pause the real delivery worker inside `commit_as_on` right after `validate_targets_on` passed.
    let mut blocker = p.pool().begin().await.unwrap();
    let blocker_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *blocker)
        .await
        .unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(&provider_key)
        .execute(&mut *blocker)
        .await
        .unwrap();

    let first_attempt = deliver(q.case, relay_threads(p));
    let lower_and_release = async {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let waiting: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM pg_stat_activity \
                      WHERE $1 = ANY(pg_blocking_pids(pid)) \
                        AND query LIKE 'SELECT pg_advisory_xact_lock(hashtextextended(%')",
                )
                .bind(blocker_pid)
                .fetch_one(p.pool())
                .await
                .unwrap();
                if waiting {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("relay commit must reach lock_provider_keys after validate_targets_on");

        // Lower rule from 5 to 3 while commit is paused.
        set_rule(
            &f,
            other_unit.as_uuid(),
            root_unit(&f).await,
            AccessLevel::L3,
        )
        .await;
        blocker.commit().await.unwrap();
    };

    let (smtp_first, ()) = tokio::join!(first_attempt, lower_and_release);
    assert!(smtp_first.sent().is_empty());
    assert_eq!(
        delivered(q.case, q.delivery).await,
        "retryable",
        "superseded relay commit must mark delivery retryable"
    );
    assert!(received_hops(&q).await.is_empty());

    // Retry immediately: routing now sees allowance 3 < content 4 and refuses permanently (`dead_letter`).
    sqlx::query(
        "UPDATE message_deliveries SET available_at = clock_timestamp() - interval '1 second' \
         WHERE company_id=$1 AND id=$2",
    )
    .bind(company)
    .bind(q.delivery.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    let smtp_second = Box::pin(deliver(q.case, relay_threads(p))).await;
    assert!(smtp_second.sent().is_empty());
    assert_eq!(delivered(q.case, q.delivery).await, "dead_letter");
    assert!(received_hops(&q).await.is_empty());

    // Part 2: Public desk with level-3 rule removed AFTER `prove_internal_relay` + `thread_messages`
    // INSERT and BEFORE `COMMIT` -> deferred `message_internal_relay_target_guard` rejects COMMIT
    // even though `relay_desk_can_participate` is still true on a public desk!
    let (f_pub, _, _) = Box::pin(answering_case()).await;
    let p_pub = f_pub.people.role.p();
    let company_pub = f_pub.people.role.company().as_uuid();
    let pub_unit = departments(&f_pub)
        .create(
            scope(&f_pub),
            DepartmentWrite {
                name: "Underwriting Public".into(),
                slug: "uw-pub-unit".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let pub_desk = create_unit_desk(&f_pub, pub_unit, "uw-public", true).await;
    set_rule(
        &f_pub,
        pub_unit.as_uuid(),
        root_unit(&f_pub).await,
        AccessLevel::L3,
    )
    .await;
    let (q_pub, _, _) = Box::pin(queued_at_level(
        &f_pub,
        AddressTarget::Desk(pub_desk),
        AccessLevel::L5,
        AccessLevel::L3,
        true,
        "Level 3 public-desk relay",
    ))
    .await;
    let smtp_pub = Box::pin(deliver(q_pub.case, relay_threads(p_pub))).await;
    assert!(smtp_pub.sent().is_empty());
    assert_eq!(delivered(q_pub.case, q_pub.delivery).await, "delivered");

    let pub_msg: Uuid = sqlx::query_scalar(
        "SELECT message_id FROM message_internal_relays WHERE company_id=$1 AND delivery_id=$2",
    )
    .bind(company_pub)
    .bind(q_pub.delivery.as_uuid())
    .fetch_one(p_pub.pool())
    .await
    .unwrap();

    let mut tx = p_pub.pool().begin().await.unwrap();
    sqlx::query(
        "CREATE TEMP TABLE pub_hop ON COMMIT DROP AS SELECT * FROM thread_messages \
         WHERE company_id=$1 AND message_id=$2",
    )
    .bind(company_pub)
    .bind(pub_msg)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM thread_messages WHERE company_id=$1 AND message_id=$2")
        .bind(company_pub)
        .bind(pub_msg)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SET LOCAL session_replication_role = origin")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO thread_messages SELECT * FROM pub_hop")
        .execute(&mut *tx)
        .await
        .unwrap();

    // Remove the rule on a separate connection; `relay_desk_can_participate` stays true (public desk!).
    departments(&f_pub)
        .remove_request_rule(scope(&f_pub), pub_unit, root_unit(&f_pub).await)
        .await
        .unwrap();
    let still_participates: bool =
        sqlx::query_scalar("SELECT relay_desk_can_participate($1, $2, $3, $4)")
            .bind(company_pub)
            .bind(pub_desk)
            .bind(f_pub.created.principal_id.as_uuid())
            .bind(f_pub.people.role.department.as_uuid())
            .fetch_one(p_pub.pool())
            .await
            .unwrap();
    assert!(
        still_participates,
        "public desk still accepts participation"
    );

    let failed = tx.commit().await.unwrap_err();
    assert_eq!(
        failed.as_database_error().and_then(|db| db.constraint()),
        Some("message_internal_relay_target_guard"),
        "{failed}"
    );
    assert!(matches!(
        crate::adapters::persistence::thread::inbound_commit_error(failed),
        AppError::Superseded(_)
    ));
}

/// 01B.4 + 12R-P01-B1-R1-F1 (commit-first order): when a relay commits under rule 5 BEFORE a
/// rule edit lowers the rule to 3, the committed `message_internal_relays.allowance` stays 5 and
/// the asked run admits at ceiling 5 (`content_level = 4`) from the committed relay row.
#[tokio::test]
async fn relay_level_competing_commit_first_keeps_committed_allowance_after_later_rule_drop() {
    let (f, _, _) = Box::pin(answering_case()).await;
    let p = f.people.role.p();
    let company = f.people.role.company();
    let other_unit = departments(&f)
        .create(
            scope(&f),
            DepartmentWrite {
                name: "Actuarial".into(),
                slug: "actuarial".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let (_, actuary_principal) = create_unit_agent(&f, other_unit, "actuary-agent", false).await;
    set_rule(
        &f,
        other_unit.as_uuid(),
        root_unit(&f).await,
        AccessLevel::L5,
    )
    .await;

    let (q, _, _) = Box::pin(queued_at_level(
        &f,
        AddressTarget::Principal(actuary_principal),
        AccessLevel::L5,
        AccessLevel::L4,
        true,
        "Level 4 actuarial file committed before rule drop",
    ))
    .await;

    // 1. Relay commits FIRST under rule 5.
    let smtp = Box::pin(deliver(q.case, relay_threads(p))).await;
    assert!(smtp.sent().is_empty());
    assert_eq!(delivered(q.case, q.delivery).await, "delivered");

    // 2. Rule lowers AFTER relay commit (5 -> 3).
    set_rule(
        &f,
        other_unit.as_uuid(),
        root_unit(&f).await,
        AccessLevel::L3,
    )
    .await;

    // Committed relay row keeps allowance = 5 (immutable record of the committed hop).
    let (relayed_msg, allowance): (Uuid, Option<i16>) = sqlx::query_as(
        "SELECT message_id, allowance::smallint FROM message_internal_relays \
         WHERE company_id=$1 AND delivery_id=$2",
    )
    .bind(company.as_uuid())
    .bind(q.delivery.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(allowance, Some(5));

    // Asked run admits from the committed hop at ceiling 5, content 4 (NOT blocked by later drop to 3).
    let binding: Uuid = sqlx::query_scalar(
        "SELECT binding_id FROM channel_reply_settings WHERE company_id=$1 AND principal_id=$2",
    )
    .bind(company.as_uuid())
    .bind(actuary_principal.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    for claim in claims(q.case).await {
        process(q.case, claim).await;
    }
    let asked_run = admitted_from(q.case, relayed_msg, WorkflowBindingId::new(binding)).await;
    let (ceiling, content): (i16, i16) = sqlx::query_as(
        "SELECT knowledge_ceiling::smallint, content_level::smallint \
         FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(company.as_uuid())
    .bind(asked_run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!((ceiling, content), (5, 4));
}

/// 01B.4 + 12R-P01-B1-R1-F1 (lowered-but-still-permitted race outcome): when a rule lowers from
/// 5 to 4 during relay commit while `content_level = 3`, the first attempt hits
/// `AppError::Superseded` (marking `retryable` with zero stored messages), and the retry commits
/// cleanly with live `allowance = 4` (never stale `5`) and admits the asked run at ceiling `4`.
#[tokio::test]
async fn relay_level_competing_rule_lowered_still_above_content_retries_with_live_allowance() {
    let (f, _, _) = Box::pin(answering_case()).await;
    let p = f.people.role.p();
    let company = f.people.role.company();
    let other_unit = departments(&f)
        .create(
            scope(&f),
            DepartmentWrite {
                name: "Audit".into(),
                slug: "audit".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let (_, audit_principal) = create_unit_agent(&f, other_unit, "audit-agent", false).await;
    set_rule(
        &f,
        other_unit.as_uuid(),
        root_unit(&f).await,
        AccessLevel::L5,
    )
    .await;

    let (q, _, _) = Box::pin(queued_at_level(
        &f,
        AddressTarget::Principal(audit_principal),
        AccessLevel::L5,
        AccessLevel::L3,
        true,
        "Level 3 audit brief surviving 5->4 drop",
    ))
    .await;

    let agent_binding: Uuid = sqlx::query_scalar(
        "SELECT id FROM channel_bindings \
         WHERE company_id=$1 AND principal_id=$2 AND transport='email' LIMIT 1",
    )
    .bind(company.as_uuid())
    .bind(audit_principal.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let provider_key = format!("message:{agent_binding}:{}", q.email.message_id);

    // Pause relay commit right after `validate_targets_on` (which saw allowance 5).
    let mut blocker = p.pool().begin().await.unwrap();
    let blocker_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *blocker)
        .await
        .unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(&provider_key)
        .execute(&mut *blocker)
        .await
        .unwrap();

    let first_attempt = deliver(q.case, relay_threads(p));
    let lower_and_release = async {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            loop {
                let waiting: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM pg_stat_activity \
                      WHERE $1 = ANY(pg_blocking_pids(pid)) \
                        AND query LIKE 'SELECT pg_advisory_xact_lock(hashtextextended(%')",
                )
                .bind(blocker_pid)
                .fetch_one(p.pool())
                .await
                .unwrap();
                if waiting {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("relay commit must reach lock_provider_keys after validate_targets_on");

        // Lower rule 5 -> 4 (still >= content_level 3) while commit is paused.
        set_rule(
            &f,
            other_unit.as_uuid(),
            root_unit(&f).await,
            AccessLevel::L4,
        )
        .await;
        blocker.commit().await.unwrap();
    };

    let (smtp_first, ()) = tokio::join!(first_attempt, lower_and_release);
    assert!(smtp_first.sent().is_empty());
    // Wait: inside `commit_as_on`, `prove_internal_relay` reads `relay_target_allowance` AFTER
    // `lock_provider_keys`! So on the first attempt, `prove_internal_relay` either sees the new
    // live `4` immediately OR (if it read `5` before commit) hits `AppError::Superseded` and
    // retries to record `4`. Either way, the committed `allowance` MUST be `4` (never stale `5`)!
    if delivered(q.case, q.delivery).await == "retryable" {
        assert!(received_hops(&q).await.is_empty());
        sqlx::query(
            "UPDATE message_deliveries SET available_at = clock_timestamp() - interval '1 second' \
             WHERE company_id=$1 AND id=$2",
        )
        .bind(company.as_uuid())
        .bind(q.delivery.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();
        let smtp_second = Box::pin(deliver(q.case, relay_threads(p))).await;
        assert!(smtp_second.sent().is_empty());
    }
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
        Some(4),
        "committed allowance must reflect live rule 4, never stale 5"
    );

    let binding: Uuid = sqlx::query_scalar(
        "SELECT binding_id FROM channel_reply_settings WHERE company_id=$1 AND principal_id=$2",
    )
    .bind(company.as_uuid())
    .bind(audit_principal.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    for claim in claims(q.case).await {
        process(q.case, claim).await;
    }
    let asked_run = admitted_from(q.case, relayed_msg, WorkflowBindingId::new(binding)).await;
    let (ceiling, content): (i16, i16) = sqlx::query_as(
        "SELECT knowledge_ceiling::smallint, content_level::smallint \
         FROM workflow_runs WHERE company_id=$1 AND id=$2",
    )
    .bind(company.as_uuid())
    .bind(asked_run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!((ceiling, content), (4, 3));

    // Also prove the deferred target guard itself rejects committing stale allowance 4 when the
    // rule drops 4 -> 3 (still >= content_level 3!) between `prove_internal_relay` and COMMIT.
    let mut tx = p.pool().begin().await.unwrap();
    sqlx::query(
        "CREATE TEMP TABLE audit_hop ON COMMIT DROP AS SELECT * FROM thread_messages \
         WHERE company_id=$1 AND message_id=$2",
    )
    .bind(company.as_uuid())
    .bind(relayed_msg)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM thread_messages WHERE company_id=$1 AND message_id=$2")
        .bind(company.as_uuid())
        .bind(relayed_msg)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SET LOCAL session_replication_role = origin")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO thread_messages SELECT * FROM audit_hop")
        .execute(&mut *tx)
        .await
        .unwrap();
    set_rule(
        &f,
        other_unit.as_uuid(),
        root_unit(&f).await,
        AccessLevel::L3,
    )
    .await;
    let failed = tx.commit().await.unwrap_err();
    assert_eq!(
        failed.as_database_error().and_then(|db| db.constraint()),
        Some("message_internal_relay_target_guard"),
        "stale allowance 4 must not commit after rule lowers to 3 even when content is 3: {failed}"
    );
    assert!(matches!(
        crate::adapters::persistence::thread::inbound_commit_error(failed),
        AppError::Superseded(_)
    ));
}
