//! `request_relay_` (plan 11 p03, gate 11A-P03-D1 D1.5): an agent's relay reaches another unit's
//! agent address or members-only desk only through the request allowance of its asking unit, and
//! a room only through its roster. Through the real delivery worker and relay commit, with the
//! SQL rules beside them; the relay row's asking unit is proved by its guard.
use super::*;
use crate::application::ports::department::DepartmentPersistence;

fn departments(f: &AgentCase) -> PostgresDepartments {
    PostgresDepartments::new(
        f.people.role.p().clone(),
        crate::adapters::persistence::test_support::provisioning_templates(),
    )
}

fn scope(f: &AgentCase) -> DepartmentScope {
    DepartmentScope {
        actor: f.people.role.admission.binding.target.actor,
        company: f.people.role.company(),
    }
}

/// A unit under the root that neither agent belongs to.
async fn elsewhere(f: &AgentCase) -> crate::entities::department::DepartmentId {
    departments(f)
        .create(
            scope(f),
            DepartmentWrite {
                name: "Elsewhere".into(),
                slug: "elsewhere".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id
}

/// Let the root, and so every unit, ask `asked` up to `level`, written as its manager would.
async fn root_may_ask(
    f: &AgentCase,
    asked: Uuid,
    level: crate::entities::access_level::AccessLevel,
) {
    let root: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND is_root")
            .bind(f.people.role.company().as_uuid())
            .fetch_one(f.people.role.p().pool())
            .await
            .unwrap();
    departments(f)
        .set_request_rule(
            scope(f),
            crate::entities::department::DepartmentId::new(asked),
            crate::entities::department::DepartmentId::new(root),
            level,
        )
        .await
        .unwrap();
}

/// The unit of the target's desk, or of the target agent's home.
async fn target_unit(f: &QueuedRelay) -> Uuid {
    sqlx::query_scalar(
        "SELECT COALESCE((SELECT department_id FROM channels WHERE company_id=$1 AND id=$2), \
           (SELECT member.department_id FROM department_members AS member \
             JOIN principals AS agent ON agent.company_id=member.company_id AND agent.agent_id=member.agent_id \
            WHERE member.company_id=$1 AND agent.id=$3))",
    )
    .bind(f.case.people.role.company().as_uuid())
    .bind(f.target.desk_id())
    .bind(f.target.principal_id().map(|id| id.as_uuid()))
    .fetch_one(f.case.people.role.p().pool())
    .await
    .unwrap()
}

/// The sender's asking unit as the relay source proves it: its producer run's unit.
async fn asking_unit(f: &QueuedRelay) -> Option<Uuid> {
    sqlx::query_scalar(
        "SELECT run_asking_unit($1, seal.producer_run_id, author.agent_id) \
         FROM message_deliveries AS delivery \
         JOIN messages AS message ON message.company_id=delivery.company_id AND message.id=delivery.message_id \
         JOIN principals AS author ON author.company_id=message.company_id AND author.id=message.author_principal_id \
         JOIN workflow_message_producer_seals AS seal ON seal.company_id=message.company_id AND seal.message_id=message.id \
         WHERE delivery.company_id=$1 AND delivery.id=$2",
    )
    .bind(f.case.people.role.company().as_uuid())
    .bind(f.delivery.as_uuid())
    .fetch_one(f.case.people.role.p().pool())
    .await
    .unwrap()
}

/// The SQL write rule for the relay's target, as the deferred guard and admission run it.
async fn sql_admits(f: &QueuedRelay, writer: Uuid, asking: Option<Uuid>) -> bool {
    sqlx::query_scalar(
        "SELECT CASE WHEN $2::uuid IS NOT NULL THEN relay_desk_can_participate($1,$2,$4,$5) \
           ELSE principal_direct_can_participate($1,$3,$4,$5) END",
    )
    .bind(f.case.people.role.company().as_uuid())
    .bind(f.target.desk_id())
    .bind(f.target.principal_id().map(|id| id.as_uuid()))
    .bind(writer)
    .bind(asking)
    .fetch_one(f.case.people.role.p().pool())
    .await
    .unwrap()
}

/// Deliver and report the delivery's state and how many hops arrived.
async fn delivered_hops(f: &QueuedRelay) -> (String, usize) {
    let smtp = Box::pin(deliver(&f.case, relay_threads(f.case.people.role.p()))).await;
    assert!(smtp.sent().is_empty(), "an internal hop never reaches SMTP");
    (
        delivered(&f.case, f.delivery).await,
        received(f).await.len(),
    )
}

/// A members-only desk of another unit: refused without a rule (routing and SQL agree), admitted
/// with one, and the stored relay row carries the proved asking unit.
#[tokio::test]
async fn request_relay_another_units_members_desk_needs_a_rule() {
    use crate::entities::access_level::AccessLevel;
    let f = Box::pin(queued(Receiver::OtherDepartment)).await;
    let writer = f.case.created.principal_id.as_uuid();
    let asking = asking_unit(&f).await;
    assert!(asking.is_some(), "an agent sender asks from a unit");
    assert!(!sql_admits(&f, writer, asking).await);
    root_may_ask(&f.case, target_unit(&f).await, AccessLevel::L0).await;
    assert!(
        sql_admits(&f, writer, asking).await,
        "SQL and routing agree"
    );
    // A missing asking unit (a deleted one) allows nothing.
    assert!(!sql_admits(&f, writer, Some(Uuid::new_v4())).await);
    assert_eq!(delivered_hops(&f).await, ("delivered".to_owned(), 1));
    let stored: Option<Uuid> = sqlx::query_scalar(
        "SELECT asking_unit_id FROM message_internal_relays WHERE company_id=$1 AND delivery_id=$2",
    )
    .bind(f.case.people.role.company().as_uuid())
    .bind(f.delivery.as_uuid())
    .fetch_one(f.case.people.role.p().pool())
    .await
    .unwrap();
    assert_eq!(stored, asking);
}

/// The same desk without a rule: the relay is refused by routing, nothing is stored.
#[tokio::test]
async fn request_relay_another_units_members_desk_without_a_rule_is_refused() {
    let f = Box::pin(queued(Receiver::OtherDepartment)).await;
    assert_eq!(delivered_hops(&f).await, ("dead_letter".to_owned(), 0));
}

/// A private agent homed in another unit: its address takes no relay without a rule, and does
/// with one, or when the address allows external messages (`open_to_public`). In its own unit
/// (the fixture's case) the allowance is the top level.
#[tokio::test]
async fn request_relay_another_units_agent_address_needs_a_rule() {
    use crate::entities::access_level::AccessLevel;
    for (ruled, open) in [(false, false), (true, false), (false, true)] {
        let f = Box::pin(queued(Receiver::PrivateAgent)).await;
        let writer = f.case.created.principal_id.as_uuid();
        let asking = asking_unit(&f).await;
        assert!(sql_admits(&f, writer, asking).await, "same unit");
        let unit = elsewhere(&f.case).await;
        departments(&f.case)
            .add_member(scope(&f.case), unit, f.target.principal_id().unwrap())
            .await
            .unwrap();
        assert_eq!(target_unit(&f).await, unit.as_uuid(), "its home moved");
        if ruled {
            root_may_ask(&f.case, unit.as_uuid(), AccessLevel::L0).await;
        }
        if open {
            sqlx::query("UPDATE principals SET open_to_public=true WHERE id=$1")
                .bind(f.target.principal_id().unwrap().as_uuid())
                .execute(f.case.people.role.p().pool())
                .await
                .unwrap();
        }
        let admitted = ruled || open;
        assert_eq!(sql_admits(&f, writer, asking).await, admitted);
        let expected = if admitted {
            ("delivered".to_owned(), 1)
        } else {
            ("dead_letter".to_owned(), 0)
        };
        assert_eq!(
            delivered_hops(&f).await,
            expected,
            "ruled {ruled}, open {open}"
        );
    }
}

/// A room takes relays from its roster only: an agent of the room's own unit (allowance 9) that
/// is not on the roster is refused by the SQL rule, while a members-only desk of that unit takes
/// it. This is the `kind = 'desk'` guard on the rule arm.
#[tokio::test]
async fn request_relay_room_needs_its_roster_not_the_allowance() {
    let f = Box::pin(queued(Receiver::Room)).await;
    let rostered = f.case.created.principal_id.as_uuid();
    let asking = asking_unit(&f).await;
    assert!(sql_admits(&f, rostered, asking).await, "on the roster");
    let outsider = Box::pin(department_agent(&f.case)).await;
    let outsider: Uuid = sqlx::query_scalar("SELECT id FROM principals WHERE agent_id=$1")
        .bind(outsider)
        .fetch_one(f.case.people.role.p().pool())
        .await
        .unwrap();
    let home: Uuid = sqlx::query_scalar(
        "SELECT department_id FROM department_members WHERE company_id=$1 AND principal_id=$2",
    )
    .bind(f.case.people.role.company().as_uuid())
    .bind(outsider)
    .fetch_one(f.case.people.role.p().pool())
    .await
    .unwrap();
    assert_eq!(home, target_unit(&f).await, "the room's own unit");
    let top: Option<i16> = sqlx::query_scalar("SELECT request_allowance($1,$2,$3,$3)")
        .bind(f.case.people.role.company().as_uuid())
        .bind(outsider)
        .bind(home)
        .fetch_one(f.case.people.role.p().pool())
        .await
        .unwrap();
    assert_eq!(top, Some(9));
    assert!(
        !sql_admits(&f, outsider, Some(home)).await,
        "not on the roster"
    );
    // The same unit's members-only desk takes the outsider through the allowance.
    let desk = crate::adapters::persistence::test_support::create_channel(
        f.case.people.role.p(),
        f.case.people.role.company().as_uuid(),
        ChannelWrite {
            name: "Members desk".into(),
            slug: "members-desk".into(),
            enabled: true,
            department_id: Some(crate::entities::department::DepartmentId::new(home)),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let admitted: bool = sqlx::query_scalar("SELECT relay_desk_can_participate($1,$2,$3,$4)")
        .bind(f.case.people.role.company().as_uuid())
        .bind(desk.id)
        .bind(outsider)
        .bind(home)
        .fetch_one(f.case.people.role.p().pool())
        .await
        .unwrap();
    assert!(admitted);
}

/// A stored `message_internal_relays` row: message, delivery, part, source channel, source
/// principal, sender, asking unit, carried level, exactness, sender ceiling and allowance.
type RelayRow = (
    Uuid,
    Uuid,
    i32,
    Option<Uuid>,
    Option<Uuid>,
    Option<Uuid>,
    Option<Uuid>,
    Option<i16>,
    Option<bool>,
    Option<i16>,
    Option<i16>,
);

/// R3-S1: the relay row's asking unit is proved by its guard. A row written with another unit
/// is refused; the proved one is accepted. No foreign key holds the unit (R2-F2).
#[tokio::test]
async fn request_relay_forged_asking_unit_is_refused_by_the_row_guard() {
    let f = Box::pin(queued(Receiver::SameDepartment)).await;
    assert_eq!(delivered_hops(&f).await, ("delivered".to_owned(), 1));
    let p = f.case.people.role.p();
    let company = f.case.people.role.company().as_uuid();
    let mut tx = p.pool().begin().await.unwrap();
    // Take the stored row out with triggers off, then put it back as a writer would.
    let row: RelayRow = sqlx::query_as(
        "SELECT message_id, delivery_id, part_index, source_channel_id, source_principal_id, \
               sender_principal_id, asking_unit_id, content_level::smallint, content_exact, \
               sender_ceiling::smallint, allowance::smallint FROM message_internal_relays \
             WHERE company_id=$1 AND delivery_id=$2",
    )
    .bind(company)
    .bind(f.delivery.as_uuid())
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM message_internal_relays WHERE company_id=$1 AND message_id=$2")
        .bind(company)
        .bind(row.0)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SET LOCAL session_replication_role = origin")
        .execute(&mut *tx)
        .await
        .unwrap();
    let insert = |asking: Option<Uuid>| {
        sqlx::query(
            "INSERT INTO message_internal_relays (company_id, message_id, delivery_id, part_index, \
               source_channel_id, source_principal_id, sender_principal_id, asking_unit_id, \
               content_level, content_exact, sender_ceiling, allowance) \
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9::smallint,$10,$11::smallint,$12::smallint)",
        )
        .bind(company)
        .bind(row.0)
        .bind(row.1)
        .bind(row.2)
        .bind(row.3)
        .bind(row.4)
        .bind(row.5)
        .bind(asking)
        .bind(row.7)
        .bind(row.8)
        .bind(row.9)
        .bind(row.10)
    };
    sqlx::query("SAVEPOINT forged")
        .execute(&mut *tx)
        .await
        .unwrap();
    let forged = insert(Some(Uuid::new_v4()))
        .execute(&mut *tx)
        .await
        .unwrap_err();
    assert_eq!(
        forged
            .as_database_error()
            .and_then(|error| error.constraint()),
        Some("message_internal_relay_guard")
    );
    sqlx::query("ROLLBACK TO SAVEPOINT forged")
        .execute(&mut *tx)
        .await
        .unwrap();
    let proved = insert(row.6).execute(&mut *tx).await;
    assert!(
        proved
            .as_ref()
            .err()
            .and_then(|error| error.as_database_error())
            .and_then(|error| error.constraint())
            != Some("message_internal_relay_guard"),
        "{proved:?}"
    );
    tx.rollback().await.unwrap();
    let foreign_keys: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_constraint WHERE conrelid='message_internal_relays'::regclass \
           AND contype='f' AND conkey @> ARRAY[(SELECT attnum FROM pg_attribute \
             WHERE attrelid='message_internal_relays'::regclass AND attname='asking_unit_id')]",
    )
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(foreign_keys, 0, "a deleted unit never blocks on its relays");
}

async fn root(f: &AgentCase) -> crate::entities::department::DepartmentId {
    crate::entities::department::DepartmentId::new(
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND is_root")
            .bind(f.people.role.company().as_uuid())
            .fetch_one(f.people.role.p().pool())
            .await
            .unwrap(),
    )
}

/// `request_competing_` (D1.6), relay then removal: a relay stored before the rule's removal
/// stays stored (the serial order "relay, then removal"), but admission rechecks the direct rule
/// live with the relay row's asking unit, so it starts no run. With the rule kept, it starts one.
#[tokio::test]
async fn request_competing_relay_stored_then_rule_removed_starts_no_run() {
    use crate::entities::access_level::AccessLevel;
    for removed in [false, true] {
        let f = Box::pin(queued(Receiver::PrivateAgent)).await;
        let principal = f.target.principal_id().unwrap();
        let unit = elsewhere(&f.case).await;
        departments(&f.case)
            .add_member(scope(&f.case), unit, principal)
            .await
            .unwrap();
        root_may_ask(&f.case, unit.as_uuid(), AccessLevel::L0).await;
        assert_eq!(delivered_hops(&f).await, ("delivered".to_owned(), 1));
        if removed {
            departments(&f.case)
                .remove_request_rule(scope(&f.case), unit, root(&f.case).await)
                .await
                .unwrap();
        }
        for claim in claims(&f.case).await {
            process(&f.case, claim).await;
        }
        let runs: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM workflow_runs WHERE company_id=$1 AND principal_id=$2",
        )
        .bind(f.case.people.role.company().as_uuid())
        .bind(principal.as_uuid())
        .fetch_one(f.case.people.role.p().pool())
        .await
        .unwrap();
        assert_eq!(runs, i64::from(!removed), "removed: {removed}");
    }
}

/// `request_competing_` (R2-F1), removal inside the relay commit: a rule removed after the
/// relay's checks and before its `COMMIT` fails the deferred target guard at commit, which the
/// relay commit's own error mapping turns into superseded (routed again, then refused by routing).
#[tokio::test]
async fn request_competing_rule_removed_before_relay_commit_fails_the_deferred_guard() {
    use crate::entities::access_level::AccessLevel;
    let f = Box::pin(queued(Receiver::OtherDepartment)).await;
    let asked = target_unit(&f).await;
    root_may_ask(&f.case, asked, AccessLevel::L0).await;
    assert_eq!(delivered_hops(&f).await, ("delivered".to_owned(), 1));
    let p = f.case.people.role.p();
    let company = f.case.people.role.company().as_uuid();
    let mut tx = p.pool().begin().await.unwrap();
    let message: Uuid = sqlx::query_scalar(
        "SELECT message_id FROM message_internal_relays WHERE company_id=$1 AND delivery_id=$2",
    )
    .bind(company)
    .bind(f.delivery.as_uuid())
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    // Take the hop's thread entry out with triggers off and write it again: the relay commit's
    // checks pass now and its deferred target guard is queued for `COMMIT`.
    sqlx::query(
        "CREATE TEMP TABLE hop ON COMMIT DROP AS SELECT * FROM thread_messages          WHERE company_id=$1 AND message_id=$2",
    )
    .bind(company)
    .bind(message)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("SET LOCAL session_replication_role = replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    let entries = sqlx::query("DELETE FROM thread_messages WHERE company_id=$1 AND message_id=$2")
        .bind(company)
        .bind(message)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(entries.rows_affected(), 1);
    sqlx::query("SET LOCAL session_replication_role = origin")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO thread_messages SELECT * FROM hop")
        .execute(&mut *tx)
        .await
        .unwrap();
    // The removal commits through the production writer without waiting on the relay.
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        departments(&f.case).remove_request_rule(
            scope(&f.case),
            crate::entities::department::DepartmentId::new(asked),
            root(&f.case).await,
        ),
    )
    .await
    .expect("a rule removal does not wait on a relay commit")
    .unwrap();
    let failed = tx.commit().await.unwrap_err();
    assert_eq!(
        failed
            .as_database_error()
            .and_then(|error| error.constraint()),
        Some("message_internal_relay_target_guard"),
        "{failed}"
    );
    // The relay commit maps exactly this failure to superseded, so the worker routes it again.
    assert!(matches!(
        crate::adapters::persistence::thread::inbound_commit_error(failed),
        crate::app_error::AppError::Superseded(_)
    ));
}

/// Plan 11 p05 (closing the p03 declared proof gap): end-to-end delivery worker retry after a
/// superseded relay commit. Holding the desk's channel gate pauses the relay inside `commit_as_on`
/// after routing passed under an active request rule; removing the rule commits without waiting;
/// releasing the gate makes the relay's `COMMIT` fail `message_internal_relay_target_guard`
/// (`AppError::Superseded`), so the worker records `retryable`, and the next delivery pass
/// re-routes under the removed rule and refuses permanently (`dead_letter`) with zero stored hops
/// and zero SMTP sends.
#[tokio::test]
async fn request_competing_worker_retries_after_superseded_relay_commit_and_refuses() {
    use crate::entities::access_level::AccessLevel;

    let f = Box::pin(queued(Receiver::OtherDepartment)).await;
    let asked = target_unit(&f).await;
    root_may_ask(&f.case, asked, AccessLevel::L0).await;
    let p = f.case.people.role.p();
    let company = f.case.people.role.company().as_uuid();
    let desk = f.target.desk_id().unwrap();
    let desk_binding: Uuid = sqlx::query_scalar(
        "SELECT id FROM channel_bindings \
         WHERE company_id = $1 AND channel_id = $2 AND transport = 'email' LIMIT 1",
    )
    .bind(company)
    .bind(desk)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let provider_key = format!("message:{desk_binding}:{}", f.email.message_id);

    // Hold the destination binding's provider message key lock so the delivery worker's first
    // relay attempt passes BOTH routing AND `validate_targets_on` under the active request rule,
    // then pauses at `lock_provider_keys` right before writing `thread_messages` and committing.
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

    let first_attempt = deliver(&f.case, relay_threads(p));
    let revoke_and_release = async {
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
        .expect("relay commit must reach `lock_provider_keys` after `validate_targets_on`");

        // Remove the request rule AFTER `validate_targets_on` passed and BEFORE `COMMIT`.
        departments(&f.case)
            .remove_request_rule(
                scope(&f.case),
                crate::entities::department::DepartmentId::new(asked),
                root(&f.case).await,
            )
            .await
            .unwrap();
        blocker.commit().await.unwrap();
    };

    let (smtp_first, ()) = tokio::join!(first_attempt, revoke_and_release);
    assert!(
        smtp_first.sent().is_empty(),
        "superseded internal relay must never fall through to SMTP"
    );
    assert_eq!(
        delivered(&f.case, f.delivery).await,
        "retryable",
        "deferred guard supersession must make the delivery worker mark the delivery retryable"
    );
    assert!(
        received(&f).await.is_empty(),
        "superseded relay commit must store no message on the target desk"
    );

    // Make the retryable delivery due immediately and run the worker again: routing now observes
    // the removed request rule and settles permanently as `dead_letter`.
    sqlx::query(
        "UPDATE message_deliveries SET available_at = clock_timestamp() - interval '1 second' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company)
    .bind(f.delivery.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    let smtp_second = Box::pin(deliver(&f.case, relay_threads(p))).await;
    assert!(
        smtp_second.sent().is_empty(),
        "refused internal relay retry must never fall through to SMTP"
    );
    assert_eq!(
        delivered(&f.case, f.delivery).await,
        "dead_letter",
        "re-routed retry under the removed rule must refuse permanently"
    );
    assert!(received(&f).await.is_empty());
}
