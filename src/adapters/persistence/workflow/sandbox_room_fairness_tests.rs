//! The room claim counts a promotion that PostgreSQL has written but cannot yet commit.
use super::{sandbox_binding_setup_tests::publish_fixture_workflow_on, *};
use crate::adapters::persistence::jsonb_test_support::LogCapture;
use crate::adapters::persistence::test_support::{register_native_agent_address, thread_use_cases};
use crate::application::ports::{
    channel::{ChannelPersistence, ChannelWrite, RoomCreate},
    sandbox::{CreateSandbox, SandboxPersistence},
};
use crate::application::use_cases::agent::{AgentPersistence, AgentWrite};
use crate::application::workflow::{
    WorkflowService,
    activation::{ActivationRequest, WorkflowJobId},
    binding::BindingRunAs,
    lease::WorkflowWorkerId,
    lifecycle::provisioned_room_binding,
    message_admission::{MessageAdmissions, MessageIntentWorkerId},
    room_turns::{ClaimedTurn, RoomTurnQueue, RoomTurns},
    sandbox_control::{SandboxController, SandboxInject},
};
use crate::entities::{
    access_level::AccessLevel, company::SandboxKind, department::DepartmentId,
    room_addressing::MentionSpan, transport::PrincipalId,
};
use crate::use_cases::thread::{CanonicalMessageIngress, IngressOrigin};
use serde_json::json;
use std::time::Duration;
use tracing::instrument::WithSubscriber;

struct Room {
    company: CompanyId,
    id: Uuid,
    agent: PrincipalId,
    mention: String,
    author: Option<PrincipalId>,
}

fn admission(
    p: &PostgresPersistence,
) -> WorkflowService<
    PostgresPersistence,
    PostgresPersistence,
    PostgresPersistence,
    PostgresPersistence,
    Preflight,
> {
    WorkflowService::new(p.clone(), p.clone(), p.clone(), p.clone(), Preflight)
}

async fn setup(source: &Fixture, original: Option<PrincipalId>, slug: &str) -> Room {
    let p = &source.persistence;
    let actor = source.target.actor;
    let (company, author, seat) = if let Some(original) = original {
        let (company, _) = p
            .create_sandbox(&CreateSandbox {
                source: source.target.company,
                creator: actor.user_id(),
                kind: SandboxKind::Interactive,
                label: slug.into(),
                ttl: chrono::Duration::minutes(30),
                ceiling: AccessLevel::L1,
            })
            .await
            .unwrap();
        let company = CompanyId::new(company.id);
        let standin = p.create_standin(company, original).await.unwrap();
        let root = p.test_root_unit(company.as_uuid()).await;
        let mut tx = p.pool().begin().await.unwrap();
        sqlx::query("INSERT INTO department_members(company_id,department_id,principal_id,access_level) VALUES($1,$2,$3,1)")
            .bind(company.as_uuid()).bind(root).bind(standin.as_uuid()).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO department_roles(company_id,department_id,principal_id,role) VALUES($1,$2,$3,'admin')")
            .bind(company.as_uuid()).bind(root).bind(standin.as_uuid()).execute(&mut *tx).await.unwrap();
        sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=$1")
            .bind(company.as_uuid())
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        (company, Some(standin), BindingRunAs::StandIn(standin))
    } else {
        (source.target.company, None, actor.into())
    };
    let agent = AgentPersistence::create(
        p,
        company.as_uuid(),
        AgentWrite {
            name: slug.into(),
            slug: slug.into(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    register_native_agent_address(p, &agent).await;
    let agent_id = agent.id;
    let principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND agent_id=$2")
            .bind(company.as_uuid())
            .bind(agent_id)
            .fetch_one(p.pool())
            .await
            .unwrap();
    let agent = PrincipalId::new(principal);
    let handle: String = sqlx::query_scalar(
        "SELECT slug::text FROM addresses WHERE company_id=$1 AND principal_id=$2 AND is_primary",
    )
    .bind(company.as_uuid())
    .bind(principal)
    .fetch_one(p.pool())
    .await
    .unwrap();
    let owner = PrincipalId::new(source.principal(actor.user_id()).await);
    let room = ChannelPersistence::create_room(
        p,
        actor,
        company.as_uuid(),
        RoomCreate {
            settings: ChannelWrite {
                name: format!("Room {slug}"),
                slug: format!("{slug}-room"),
                enabled: true,
                department_id: Some(DepartmentId::new(p.test_root_unit(company.as_uuid()).await)),
                ..Default::default()
            },
            members: vec![author.unwrap_or(owner), agent],
        },
    )
    .await
    .unwrap()
    .id;
    let mut definition = crate::application::workflow::channel_reply::examples::response_examples()
        .remove(0)
        .source;
    let history: serde_json::Value = serde_json::from_str(
        &crate::application::workflow::registry::example("context.history")
            .unwrap()
            .source,
    )
    .unwrap();
    definition["entry"] = json!("history");
    definition["steps"]["history"] = history["steps"]["start"].clone();
    definition["steps"]["history"]["routes"]["success"] = json!("start");
    let mentions = json!({"type":"array","maxItems":16,"items":{"type":"string","maxLength":160}});
    definition["output_schema"]["properties"]["mentions"] = mentions.clone();
    definition["steps"]["start"]["with"]["output_schema"]["literal"]["properties"]["mentions"] =
        mentions;
    let mut tx = p.pool().begin().await.unwrap();
    lease::lock_lease_company_on(&mut tx, company)
        .await
        .unwrap();
    let bundle =
        publish_fixture_workflow_on(&mut tx, company, actor, Some(agent_id), definition).await;
    let binding = WorkflowBindingId::new(Uuid::new_v4());
    let direct = binding::ConfiguredBinding::new(
        binding::BindingConfiguration {
            escalation: None,
            company_id: company,
            id: binding,
            revision: BindingRevision::new(1).unwrap(),
            params: json!({}),
            resources: Default::default(),
            run_as: seat,
            message_trigger: None,
        },
        bundle,
    )
    .unwrap();
    let commands = provisioned_room_binding(
        BindingTarget {
            company,
            actor,
            binding,
        },
        seat,
        RelatedChannelId::new(room),
        agent,
        &direct,
    )
    .unwrap();
    for command in &commands {
        bindings::save_binding_on(&mut tx, command).await.unwrap();
    }
    channel_reply::bootstrap_member_on(&mut tx, company, room, agent, actor, binding)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    Room {
        company,
        id: room,
        agent,
        mention: format!("@{handle}"),
        author,
    }
}

async fn record_message(source: &Fixture, room: &Room, label: &str) {
    let p = &source.persistence;
    let threads = thread_use_cases(p, "agents.test");
    let mentions = vec![MentionSpan {
        start: 0,
        end: room.mention.len(),
        principal: room.agent,
    }];
    let body = format!("{} {label}", room.mention);
    let target = AddressTarget::Desk(room.id);
    let result = if let Some(author) = room.author {
        threads
            .inject_sandbox(
                p,
                SandboxController::Operator(source.target.actor),
                SandboxInject {
                    company: room.company,
                    target,
                    author,
                    target_thread_id: None,
                    reply_to: None,
                    subject: Some(label.into()),
                    body,
                    content_level: AccessLevel::PUBLIC,
                    mentions,
                    key: IdempotencyKey::parse(label).unwrap(),
                },
            )
            .await
    } else {
        threads
            .ingest_canonical(
                CanonicalMessageIngress::new(
                    room.company.as_uuid(),
                    target,
                    crate::application::ports::thread::qualified_email_identity(
                        "workflow@example.test",
                    )
                    .unwrap(),
                    body,
                    IngressOrigin::TrustedApplication,
                )
                .with_subject(label)
                .with_mentions(mentions),
            )
            .await
    }
    .unwrap();
    assert!(result.accepted, "{:?}", result.rejection);
}

async fn enqueue(source: &Fixture, room: &Room, label: &str) {
    record_message(source, room, label).await;
    let p = &source.persistence;
    let intents = MessageAdmissions::new(p.clone(), admission(p), p.clone());
    for work in intents
        .claim(MessageIntentWorkerId(Uuid::new_v4()), 8)
        .await
        .unwrap()
    {
        intents.process(work).await.unwrap();
    }
}

async fn claim(p: &PostgresPersistence, page: u16) -> Vec<ClaimedTurn> {
    p.claim_turns(MessageIntentWorkerId(Uuid::new_v4()), page)
        .await
        .unwrap()
}

async fn charged(p: &PostgresPersistence) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM room_turns WHERE NOT company_is_production(company_id)
        AND (state IN ('active','cancelling') OR (state='queued' AND claim_generation IS NOT NULL))")
        .fetch_one(p.pool()).await.unwrap()
}

#[tokio::test]
async fn sandbox_worker_fairness_room_cleanup_commit_cannot_lose_production_claim() {
    Box::pin(verify_room_cleanup_handoff()).await;
}

async fn verify_room_cleanup_handoff() {
    use crate::application::workflow::room_turns::{MAX_TURN_ATTEMPTS, RoomTurnPass};

    let source = Fixture::new().await;
    let p = &source.persistence;
    let actor = source.target.actor.user_id();
    super::message_tests::support::verify_email(&source, actor).await;
    let original = PrincipalId::new(source.principal(actor).await);
    let isolated = setup(&source, Some(original), "cleanup").await;
    let production = setup(&source, None, "cleanup-production").await;
    let worker = RoomTurns::new(p.clone(), admission(p));
    enqueue(&source, &isolated, "final-attempt").await;
    let mut last = None;
    for _ in 0..MAX_TURN_ATTEMPTS {
        let turn = claim(p, 1).await.pop().unwrap();
        sqlx::query(
            "UPDATE room_turns SET lease_expires_at=clock_timestamp()-interval '1 second'
            WHERE company_id=$1 AND id=$2 AND claim_generation=$3",
        )
        .bind(turn.claim.company.as_uuid())
        .bind(turn.claim.turn)
        .bind(turn.claim.generation)
        .execute(p.pool())
        .await
        .unwrap();
        last = Some(turn);
    }
    let last = last.unwrap();
    assert_eq!(charged(p).await, 1);
    enqueue(&source, &production, "while-discussion-locked").await;
    let mut hold = p.pool().begin().await.unwrap();
    sqlx::query("SELECT discussion.id FROM room_discussions AS discussion
        JOIN room_turns AS turn ON turn.company_id=discussion.company_id AND turn.discussion_id=discussion.id
        WHERE turn.company_id=$1 AND turn.id=$2 AND discussion.state='open' FOR UPDATE OF discussion")
        .bind(isolated.company.as_uuid()).bind(last.claim.turn).fetch_one(&mut *hold).await.unwrap();
    let worker_id = MessageIntentWorkerId(Uuid::new_v4());
    let logs = LogCapture::default();
    tokio::time::timeout(
        Duration::from_secs(2),
        worker.pass(worker_id).with_subscriber(logs.dispatch()),
    )
    .await
    .expect("deferred sandbox commit cannot hold production until the discussion unlocks");
    assert!(
        logs.text()
            .contains("canceling statement due to lock timeout"),
        "{}",
        logs.text()
    );
    assert_room_production_admitted(p, &production).await;
    let untouched: bool = sqlx::query_scalar(
        "SELECT state='queued' AND claim_generation=$3 AND attempts=$4
        FROM room_turns WHERE company_id=$1 AND id=$2",
    )
    .bind(isolated.company.as_uuid())
    .bind(last.claim.turn)
    .bind(last.claim.generation)
    .bind(MAX_TURN_ATTEMPTS)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(untouched);
    assert_eq!(charged(p).await, 1);
    hold.commit().await.unwrap();
    worker.pass(worker_id).await;
    let settled: (String, String, bool) = sqlx::query_as(
        "SELECT turn.state,discussion.state,turn.claim_generation IS NULL FROM room_turns AS turn
          JOIN room_discussions AS discussion ON discussion.company_id=turn.company_id AND discussion.id=turn.discussion_id
         WHERE turn.company_id=$1 AND turn.id=$2",
    ).bind(isolated.company.as_uuid()).bind(last.claim.turn).fetch_one(p.pool()).await.unwrap();
    assert_eq!(settled, ("failed".into(), "closed".into(), true));
    assert_eq!(charged(p).await, 0);

    // A non-timeout sandbox claim error must preserve the next committed production page too.
    let production = setup(&source, None, "claim-error-production").await;
    enqueue(&source, &isolated, "room-claim-error").await;
    enqueue(&source, &production, "room-claim-error-production").await;
    install_claim_failure(p, "room_turns").await;
    let logs = LogCapture::default();
    worker
        .pass(worker_id)
        .with_subscriber(logs.dispatch())
        .await;
    assert!(
        logs.text().contains("fixture sandbox claim failure"),
        "{}",
        logs.text()
    );
    assert_room_production_admitted(p, &production).await;
    assert_eq!(charged(p).await, 0);
    sqlx::query("DROP TRIGGER test_sandbox_claim_failure ON room_turns")
        .execute(p.pool())
        .await
        .unwrap();
    worker.pass(worker_id).await;
    assert_eq!(charged(p).await, 1);
}

#[tokio::test]
async fn sandbox_worker_fairness_message_claim_error_cannot_lose_production_claim() {
    Box::pin(verify_message_claim_handoff()).await;
}

async fn verify_message_claim_handoff() {
    use crate::application::workflow::message_admission::MessageAdmissionWorker;
    use tokio_util::sync::CancellationToken;

    let source = Fixture::new().await;
    let p = &source.persistence;
    let actor = source.target.actor.user_id();
    super::message_tests::support::verify_email(&source, actor).await;
    let original = PrincipalId::new(source.principal(actor).await);
    let isolated = setup(&source, Some(original), "intent-error").await;
    let production = setup(&source, None, "intent-error-production").await;
    record_message(&source, &isolated, "intent-claim-error").await;
    record_message(&source, &production, "intent-claim-error-production").await;
    install_claim_failure(p, "workflow_message_intents").await;
    let worker = MessageAdmissionWorker {
        admissions: MessageAdmissions::new(p.clone(), admission(p), p.clone()),
        worker: MessageIntentWorkerId(Uuid::new_v4()),
        poll: Duration::from_millis(100),
        rooms: Some(std::sync::Arc::new(RoomTurns::new(p.clone(), admission(p)))),
    };
    let stop = CancellationToken::new();
    let notify = tokio::sync::Notify::new();
    let logs = LogCapture::default();
    let (_, admitted) = tokio::join!(
        Box::pin(worker.run(&notify, &stop).with_subscriber(logs.dispatch())),
        async {
            let result = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let ready: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM workflow_runs WHERE company_id=$1 AND channel_id=$2)",
                ).bind(production.company.as_uuid()).bind(production.id).fetch_one(p.pool()).await.unwrap();
                if ready {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }).await;
            stop.cancel();
            result
        }
    );
    admitted.expect("the production message and room workers receive their original claims");
    assert!(
        logs.text().contains("fixture sandbox claim failure"),
        "{}",
        logs.text()
    );
    assert_room_production_admitted(p, &production).await;
    for (room, expected) in [
        (&production, ("done", 1_i16)),
        (&isolated, ("pending", 0_i16)),
    ] {
        let outcome: (String, i16) = sqlx::query_as(
            "SELECT state,attempts FROM workflow_message_intents WHERE company_id=$1 AND channel_id=$2",
        ).bind(room.company.as_uuid()).bind(room.id).fetch_one(p.pool()).await.unwrap();
        assert_eq!((outcome.0.as_str(), outcome.1), expected);
    }
    sqlx::query("DROP TRIGGER test_sandbox_claim_failure ON workflow_message_intents")
        .execute(p.pool())
        .await
        .unwrap();
    let retry = worker.admissions.claim(worker.worker, 8).await.unwrap();
    assert_eq!(retry.len(), 1);
    assert_eq!(retry[0].claim.company, isolated.company);
}

async fn install_claim_failure(p: &PostgresPersistence, table: &str) {
    sqlx::query(
        "CREATE FUNCTION test_fail_sandbox_claim() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            IF NOT company_is_production(NEW.company_id) AND NEW.claim_generation IS NOT NULL THEN
                RAISE EXCEPTION 'fixture sandbox claim failure';
            END IF;
            RETURN NEW;
        END $$",
    )
    .execute(p.pool())
    .await
    .unwrap();
    sqlx::query(&format!(
        "CREATE TRIGGER test_sandbox_claim_failure AFTER UPDATE ON {table}
        FOR EACH ROW EXECUTE FUNCTION test_fail_sandbox_claim()"
    ))
    .execute(p.pool())
    .await
    .unwrap();
}

async fn assert_room_production_admitted(p: &PostgresPersistence, production: &Room) {
    let rows: Vec<(i16, bool)> = sqlx::query_as(
        "SELECT attempts,state='active' AND run_id IS NOT NULL
        FROM room_turns WHERE company_id=$1 AND channel_id=$2",
    )
    .bind(production.company.as_uuid())
    .bind(production.id)
    .fetch_all(p.pool())
    .await
    .unwrap();
    assert_eq!(rows, [(1, true)]);
}

async fn verify_race(rollback: bool) {
    let source = Fixture::new().await;
    let p = &source.persistence;
    let operator = source.target.actor;
    super::message_tests::support::verify_email(&source, operator.user_id()).await;
    let original = PrincipalId::new(source.principal(operator.user_id()).await);
    let left = setup(&source, Some(original), "left").await;
    let right = setup(&source, Some(original), "right").await;
    let production = setup(&source, None, "ordinary").await;
    let worker = RoomTurns::new(p.clone(), admission(p));
    for (index, room) in [&left, &right, &left].into_iter().enumerate() {
        enqueue(&source, room, &format!("admit-{index}")).await;
        let turn = claim(p, 1).await.pop().unwrap();
        assert_eq!(turn.claim.company, room.company);
        worker.process(turn).await.unwrap();
        assert_eq!(charged(p).await, index as i64 + 1);
    }
    enqueue(&source, &right, "promote").await;
    let held = claim(p, 1).await.pop().unwrap();
    let id = held.claim.turn;
    let generation = held.claim.generation;
    assert_eq!(held.claim.company, right.company);
    enqueue(&source, &left, "fifth").await;
    enqueue(&source, &production, "ordinary").await;
    assert_eq!(charged(p).await, 4);

    // The test barrier holds the written promotion past lease expiry. Restore the worker's
    // lock timeout before it resumes its ordinary transaction work.
    sqlx::query("CREATE FUNCTION test_pause_room_promotion() RETURNS trigger LANGUAGE plpgsql AS $$
        DECLARE prior_timeout text;
        BEGIN
            IF NEW.id=TG_ARGV[0]::uuid AND OLD.state='queued' AND NEW.state='active' THEN
                prior_timeout := current_setting('lock_timeout');
                PERFORM set_config('lock_timeout','0',true);
                PERFORM pg_advisory_xact_lock(8835,1);
                PERFORM set_config('lock_timeout',prior_timeout,true);
                IF TG_ARGV[1]::boolean THEN RAISE EXCEPTION 'fixture rollback after promotion'; END IF;
            END IF;
            RETURN NEW;
        END $$").execute(p.pool()).await.unwrap();
    sqlx::query(&format!(
        "CREATE TRIGGER test_pause_room_promotion AFTER UPDATE ON room_turns
        FOR EACH ROW EXECUTE FUNCTION test_pause_room_promotion('{id}','{rollback}')"
    ))
    .execute(p.pool())
    .await
    .unwrap();
    let mut barrier = p.pool().begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock(8835,1)")
        .execute(&mut *barrier)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE room_turns SET lease_expires_at=clock_timestamp()+interval '1 second'
        WHERE company_id=$1 AND id=$2 AND claim_generation=$3",
    )
    .bind(right.company.as_uuid())
    .bind(id)
    .bind(generation)
    .execute(p.pool())
    .await
    .unwrap();
    let turn_input = p.turn_input(&held).await.unwrap();
    let promoted = tokio::spawn({
        let p = p.clone();
        let held = held.clone();
        async move { p.admit_sandbox_turn(&held, &turn_input).await }
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let (paused, expired): (bool, bool) = sqlx::query_as("SELECT
                EXISTS(SELECT 1 FROM pg_locks WHERE locktype='advisory' AND classid=8835 AND objid=1 AND NOT granted),
                lease_expires_at<=clock_timestamp() FROM room_turns WHERE company_id=$1 AND id=$2")
                .bind(right.company.as_uuid()).bind(id).fetch_one(p.pool()).await.unwrap();
            if paused && expired { break; }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.expect("admission holds an uncommitted activation past the database lease deadline");
    let competing = claim(p, 8).await;
    assert_eq!(competing.len(), 1);
    assert_eq!(competing[0].claim.company, production.company);
    let ordinary = competing.into_iter().next().unwrap();
    let ordinary_id = ordinary.claim.turn;
    worker.process(ordinary).await.unwrap();
    let ordinary_active: bool = sqlx::query_scalar(
        "SELECT state='active' AND run_id IS NOT NULL FROM room_turns WHERE id=$1",
    )
    .bind(ordinary_id)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(ordinary_active);
    assert_eq!(charged(p).await, 4);
    barrier.commit().await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(3), promoted)
        .await
        .unwrap()
        .unwrap();
    sqlx::query("DROP TRIGGER test_pause_room_promotion ON room_turns")
        .execute(p.pool())
        .await
        .unwrap();
    if rollback {
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("fixture rollback after promotion")
        );
        assert_eq!(charged(p).await, 4);
        let reclaimed = claim(p, 8).await;
        assert_eq!(reclaimed.len(), 1);
        assert_ne!(reclaimed[0].claim.generation, generation);
        assert_eq!(charged(p).await, 4);
        assert!(
            !p.settle_turn(held.claim, true, "room.admission_failed")
                .await
                .unwrap()
        );
        assert_eq!(
            p.admit_sandbox_turn(&held, &p.turn_input(&held).await.unwrap())
                .await
                .unwrap(),
            AdmissionResult::Stale
        );
        worker
            .process(reclaimed.into_iter().next().unwrap())
            .await
            .unwrap();
    } else {
        assert!(matches!(result.unwrap(), AdmissionResult::Created(_)));
        assert!(claim(p, 8).await.is_empty());
    }
    assert_eq!(charged(p).await, 4);
    if !rollback {
        let run: Uuid =
            sqlx::query_scalar("SELECT run_id FROM room_turns WHERE company_id=$1 AND id=$2")
                .bind(right.company.as_uuid())
                .bind(id)
                .fetch_one(p.pool())
                .await
                .unwrap();
        finish_run(p, right.company, RunId::new(run)).await;
        assert_eq!(charged(p).await, 3);
        let delayed = sqlx::query(
            "UPDATE room_turns SET available_at=clock_timestamp()+interval '10 minutes'
             WHERE company_id=$1 AND channel_id=$2 AND state='queued'",
        )
        .bind(left.company.as_uuid())
        .bind(left.id)
        .execute(p.pool())
        .await
        .unwrap();
        assert_eq!(delayed.rows_affected(), 1);
        let other = Fixture::in_database(source._db.clone(), "-second-source").await;
        let operator = other.target.actor.user_id();
        super::message_tests::support::verify_email(&other, operator).await;
        let original = PrincipalId::new(other.principal(operator).await);
        let independent = setup(&other, Some(original), "independent").await;
        enqueue(&other, &independent, "independent").await;
        let admitted = claim(p, 8).await;
        assert_eq!(admitted.len(), 1);
        assert_eq!(admitted[0].claim.company, independent.company);
        worker
            .process(admitted.into_iter().next().unwrap())
            .await
            .unwrap();
        assert_eq!(charged(p).await, 4);
        assert_job_capacity(p, production.company, independent.company).await;
    }
}

async fn assert_job_capacity(
    p: &PostgresPersistence,
    production: CompanyId,
    independent: CompanyId,
) {
    use crate::application::workflow::{
        activation::{ActivationRequest, WorkflowJobId},
        capacity::WorkflowCapacityPolicy,
        lease::{LeasePolicy, LeaseReleaseCause, WorkflowLeases, WorkflowWorkerId},
    };

    p.configure_capacity(WorkflowCapacityPolicy::new(6, 2).unwrap())
        .await
        .unwrap();
    let lease = LeasePolicy::new(Duration::from_secs(30)).unwrap();
    let jobs: Vec<(Uuid, Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT task.company_id, execution.run_id, execution.id, task.id
           FROM background_tasks AS task JOIN workflow_executions AS execution
             ON execution.company_id=task.company_id AND execution.id=task.workflow_execution_id
          WHERE execution.completed_at IS NULL",
    )
    .fetch_all(p.pool())
    .await
    .unwrap();
    let barrier = tokio::sync::Barrier::new(jobs.len());
    let claims = futures::future::join_all(jobs.iter().map(|(company, run, execution, job)| {
        let barrier = &barrier;
        async move {
            barrier.wait().await;
            p.claim_io(
                ActivationRequest {
                    company: CompanyId::new(*company),
                    run: RunId::new(*run),
                    execution: ExecutionId::new(*execution),
                    job: WorkflowJobId(*job),
                },
                WorkflowWorkerId(Uuid::new_v4()),
                lease,
            )
            .await
            .unwrap()
        }
    }))
    .await;
    assert_eq!(jobs.len(), 5);
    let claims: Vec<_> = claims.into_iter().flatten().collect();
    let owners: Vec<CompanyId> = claims
        .iter()
        .map(|claim| claim.fence.scope.company)
        .collect();
    assert_eq!(
        owners
            .iter()
            .filter(|company| **company != production && **company != independent)
            .count(),
        2
    );
    assert_eq!(
        owners
            .iter()
            .filter(|company| **company == production)
            .count(),
        1
    );
    assert_eq!(
        owners
            .iter()
            .filter(|company| **company == independent)
            .count(),
        1
    );
    let production_claim = claims
        .iter()
        .find(|claim| claim.fence.scope.company == production)
        .unwrap();
    let run = production_claim.fence.scope.run;
    p.configure_capacity(WorkflowCapacityPolicy::new(4, 1).unwrap())
        .await
        .unwrap();
    assert!(
        p.release_io(
            production_claim.fence,
            lease,
            LeaseReleaseCause::LocalInterruption,
        )
        .await
        .unwrap()
    );
    finish_run(p, production, run).await;
    let active_sandbox_claims: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM background_tasks WHERE NOT company_is_production(company_id)
          AND status='processing' AND lock_expires_at>clock_timestamp()",
    )
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(active_sandbox_claims, 3);
}

#[tokio::test]
async fn sandbox_worker_fairness_poll_skips_saturated_siblings_and_withdraws_sticky_demand() {
    Box::pin(verify_poll_sandbox_lanes()).await;
}

async fn verify_poll_sandbox_lanes() {
    use crate::application::workflow::{
        capacity::WorkflowCapacityPolicy,
        lease::{LeasePolicy, WorkflowLeases, WorkflowWorkerId},
        polling::WorkflowFairPolling,
        room_turns::RoomTurnPass,
    };

    let source = Fixture::new().await;
    let other = Fixture::in_database(source._db.clone(), "-poll-independent").await;
    for fixture in [&source, &other] {
        super::message_tests::support::verify_email(fixture, fixture.target.actor.user_id()).await;
    }
    let principal = PrincipalId::new(source.principal(source.target.actor.user_id()).await);
    let independent_principal =
        PrincipalId::new(other.principal(other.target.actor.user_id()).await);
    let p = &source.persistence;
    let owner = setup(&source, Some(principal), "poll-owner").await;
    let sticky = setup(&source, Some(principal), "poll-sticky").await;
    let noise = setup(&source, Some(principal), "poll-noise").await;
    let independent = setup(&other, Some(independent_principal), "poll-independent").await;
    let production = setup(&source, None, "poll-production").await;
    for (room, key) in [
        (&owner, "poll-owner-input"),
        (&sticky, "poll-sticky-input"),
        (&noise, "poll-noise-input"),
        (&production, "poll-production-input"),
    ] {
        enqueue(&source, room, key).await;
    }
    enqueue(&other, &independent, "independent-poll-input").await;
    let rooms = RoomTurns::new(p.clone(), admission(p));
    rooms.pass(MessageIntentWorkerId(Uuid::new_v4())).await;
    assert_eq!(charged(p).await, 4);

    p.configure_capacity(WorkflowCapacityPolicy::new(4, 1).unwrap())
        .await
        .unwrap();
    let lease = LeasePolicy::new(Duration::from_secs(60)).unwrap();
    let owner_scope = pending_room_job(p, &owner).await;
    let stale = pending_room_job(p, &sticky).await;
    let independent_scope = pending_room_job(p, &independent).await;
    let production_scope = pending_room_job(p, &production).await;
    assert!(
        p.claim_io(owner_scope, WorkflowWorkerId(Uuid::new_v4()), lease)
            .await
            .unwrap()
            .is_some()
    );

    // The cursor starts just after the production company. Either sibling would hide it if
    // the source filter were absent. The independent source still has a free sandbox slot.
    let probe = WorkflowWorkerId(Uuid::new_v4());
    put_poll_cursor(p, probe, production.company).await;
    let page = p.poll_fair(probe, 1).await.unwrap();
    assert_eq!(page.candidates.len(), 1);
    assert_eq!(page.candidates[0].scope, independent_scope);

    // Install the exact persisted state of a prior demand whose source has since saturated.
    // The production worker, rather than a targeted process call, must shed it now.
    let worker = WorkflowWorkerId(Uuid::new_v4());
    put_poll_cursor(p, worker, independent.company).await;
    put_sticky_demand(p, worker, stale).await;
    finish_through_poll(p, worker, production_scope.run).await;
    assert_poll_preserved_lanes(
        p,
        worker,
        &[owner.company, sticky.company, noise.company],
        1,
    )
    .await;

    // Fill the deployment sandbox lane with a second source. Neither source has scope
    // to occupy the production reservation, even when the real worker resumes a sticky demand.
    assert!(
        p.claim_io(independent_scope, WorkflowWorkerId(Uuid::new_v4()), lease)
            .await
            .unwrap()
            .is_some()
    );
    // Both live sources are now below their own ceiling. Only the global lane is full.
    p.configure_capacity(WorkflowCapacityPolicy::new(4, 2).unwrap())
        .await
        .unwrap();
    let next_production = setup(&source, None, "poll-production-again").await;
    enqueue(&source, &next_production, "global-sandbox-full").await;
    rooms.pass(MessageIntentWorkerId(Uuid::new_v4())).await;
    let next = pending_room_job(p, &next_production).await;
    let worker = WorkflowWorkerId(Uuid::new_v4());
    put_poll_cursor(p, worker, production.company).await;
    put_sticky_demand(p, worker, stale).await;
    finish_through_poll(p, worker, next.run).await;
    assert_poll_preserved_lanes(
        p,
        worker,
        &[
            owner.company,
            sticky.company,
            noise.company,
            independent.company,
        ],
        2,
    )
    .await;
}

async fn pending_room_job(p: &PostgresPersistence, room: &Room) -> ActivationRequest {
    let (run, execution, job): (Uuid, Uuid, Uuid) = sqlx::query_as(
        "SELECT turn.run_id,execution.id,job.id FROM room_turns AS turn
          JOIN workflow_executions AS execution ON execution.company_id=turn.company_id AND execution.run_id=turn.run_id
          JOIN background_tasks AS job ON job.company_id=execution.company_id AND job.workflow_execution_id=execution.id
         WHERE turn.company_id=$1 AND turn.channel_id=$2 AND turn.state='active' AND job.status='pending'",
    ).bind(room.company.as_uuid()).bind(room.id).fetch_one(p.pool()).await.unwrap();
    ActivationRequest {
        company: room.company,
        run: RunId::new(run),
        execution: ExecutionId::new(execution),
        job: WorkflowJobId(job),
    }
}

async fn put_poll_cursor(p: &PostgresPersistence, worker: WorkflowWorkerId, after: CompanyId) {
    sqlx::query("INSERT INTO workflow_poll_workers(worker_id,after_company) VALUES($1,$2)")
        .bind(worker.0)
        .bind(after.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();
}

async fn put_sticky_demand(
    p: &PostgresPersistence,
    worker: WorkflowWorkerId,
    scope: ActivationRequest,
) {
    sqlx::query(
        "INSERT INTO workflow_dispatch_demand(company_id,worker_id,run_id,execution_id,job_id)
        VALUES($1,$2,$3,$4,$5)",
    )
    .bind(scope.company.as_uuid())
    .bind(worker.0)
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(scope.job.0)
    .execute(p.pool())
    .await
    .unwrap();
}

async fn assert_poll_preserved_lanes(
    p: &PostgresPersistence,
    worker: WorkflowWorkerId,
    blocked: &[CompanyId],
    expected_live: i64,
) {
    let blocked: Vec<_> = blocked.iter().map(|company| company.as_uuid()).collect();
    let (sticky, visited, live, bounded): (bool, bool, i64, bool) = sqlx::query_as(
        "WITH active AS (
           SELECT company.source_company_id,count(*) AS jobs
             FROM background_tasks AS job JOIN companies AS company ON company.id=job.company_id
            WHERE company.source_company_id IS NOT NULL AND job.status='processing'
              AND job.lock_expires_at>clock_timestamp() GROUP BY company.source_company_id
         ) SELECT EXISTS(SELECT 1 FROM workflow_dispatch_demand WHERE worker_id=$1),
                  EXISTS(SELECT 1 FROM workflow_poll_companies WHERE worker_id=$1 AND company_id=ANY($2)),
                  COALESCE((SELECT sum(jobs) FROM active),0)::bigint,
                  NOT EXISTS(SELECT 1 FROM active WHERE jobs>1)",
    ).bind(worker.0).bind(&blocked).fetch_one(p.pool()).await.unwrap();
    assert_eq!(
        (sticky, visited, live, bounded),
        (false, false, expected_live, true)
    );
}

async fn finish_through_poll(p: &PostgresPersistence, worker: WorkflowWorkerId, run: RunId) {
    use crate::application::workflow::{
        lease::LeasePolicy, polling::PollPolicy, worker::WorkflowWorker,
    };
    use crate::infra::workflow::WorkflowEngine;
    use tokio_util::sync::CancellationToken;

    let engine = WorkflowEngine::for_tests(p.clone());
    let runner = WorkflowWorker {
        port: p,
        handler: engine.handler(),
        notices: None,
        worker,
        lease: LeasePolicy::new(Duration::from_secs(30)).unwrap(),
        poll: PollPolicy::new(Duration::from_millis(750), 1).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let stop = CancellationToken::new();
    let notify = tokio::sync::Notify::new();
    let (_, state) = tokio::join!(Box::pin(runner.run(&notify, &stop)), async {
        let result = tokio::time::timeout(Duration::from_secs(6), async {
            loop {
                let state: String =
                    sqlx::query_scalar("SELECT state FROM workflow_runs WHERE id=$1")
                        .bind(run.as_uuid())
                        .fetch_one(p.pool())
                        .await
                        .unwrap();
                if matches!(state.as_str(), "succeeded" | "failed" | "cancelled") {
                    return state;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        stop.cancel();
        result
    });
    assert_eq!(
        state.expect("the real worker finds and finishes production work within its poll budget"),
        "succeeded"
    );
}

async fn finish_run(p: &PostgresPersistence, company: CompanyId, run: RunId) {
    use crate::application::workflow::{
        activation::{ActivationRequest, WorkflowJobId},
        channel_reply::{
            ChannelReplyPublisher, ReplyPublicationOutcome, ReplyPublicationPage,
            ReplyPublicationWorker, ReplyPublications,
        },
        lease::{LeasePolicy, WorkflowWorkerId},
        message::MessagePlanner,
        polling::{PollCandidate, PollPolicy, PollWork},
        worker::WorkflowWorker,
    };
    use crate::infra::workflow::WorkflowEngine;
    use tokio_util::sync::CancellationToken;

    let engine = WorkflowEngine::for_tests(p.clone());
    let worker = WorkflowWorker {
        port: p,
        handler: engine.handler(),
        notices: None,
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: LeasePolicy::new(Duration::from_secs(30)).unwrap(),
        poll: PollPolicy::new(Duration::from_millis(50), 8).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let cancellation = CancellationToken::new();
    let state = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let state: String = sqlx::query_scalar(
                "SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2",
            )
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
            if matches!(state.as_str(), "succeeded" | "failed" | "cancelled") {
                return state;
            }
            let head: Option<(Uuid, Uuid)> = sqlx::query_as(
                "SELECT execution.id,job.id FROM workflow_executions AS execution
                 JOIN background_tasks AS job ON job.company_id=execution.company_id AND job.workflow_execution_id=execution.id
                 WHERE execution.company_id=$1 AND execution.run_id=$2 AND execution.completed_at IS NULL
                   AND job.status='pending' AND job.run_at<=clock_timestamp()
                 ORDER BY execution.activation DESC LIMIT 1",
            )
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .fetch_optional(p.pool())
            .await
            .unwrap();
            if let Some((execution, job)) = head {
                worker
                    .process(
                        PollCandidate {
                            work: PollWork::Job,
                            scope: ActivationRequest {
                                company,
                                run,
                                execution: ExecutionId::new(execution),
                                job: WorkflowJobId(job),
                            },
                        },
                        &cancellation,
                    )
                    .await
                    .unwrap();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the due room workflow reaches a terminal state while other leases stay live");
    assert_eq!(state, "succeeded");
    let mut replies = p
        .claim_replies(
            ReplyPublicationWorker(Uuid::new_v4()),
            ReplyPublicationPage::try_from(1).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(replies.len(), 1);
    let publisher = ChannelReplyPublisher::new(
        p.clone(),
        MessagePlanner::new(
            super::approval_test_support::composer(p),
            std::sync::Arc::new(p.clone()),
            "agents.test".into(),
        ),
    );
    let outcome = publisher
        .publish_claim(replies.pop().unwrap())
        .await
        .unwrap();
    assert!(
        matches!(outcome, ReplyPublicationOutcome::Published(_)),
        "{outcome:?}"
    );
    let (state, reason): (String, String) =
        sqlx::query_as("SELECT state,reason FROM room_turns WHERE company_id=$1 AND run_id=$2")
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert_eq!(
        (state.as_str(), reason.as_str()),
        ("completed", "room.replied")
    );
}

#[tokio::test]
async fn sandbox_worker_fairness_message_claims_bound_siblings_and_preserve_production() {
    let source = Fixture::new().await;
    let p = &source.persistence;
    let actor = source.target.actor.user_id();
    super::message_tests::support::verify_email(&source, actor).await;
    let original = PrincipalId::new(source.principal(actor).await);
    let left = Box::pin(setup(&source, Some(original), "left")).await;
    let right = Box::pin(setup(&source, Some(original), "right")).await;
    let production = Box::pin(setup(&source, None, "ordinary")).await;
    for (index, room) in [&left, &right, &left, &right, &left, &right]
        .into_iter()
        .enumerate()
    {
        record_message(&source, room, &format!("message-{index}")).await;
    }
    record_message(&source, &production, "ordinary").await;
    let worker = MessageAdmissions::new(p.clone(), admission(p), p.clone());
    let (a, b) = tokio::join!(
        worker.claim(MessageIntentWorkerId(Uuid::new_v4()), 8),
        worker.claim(MessageIntentWorkerId(Uuid::new_v4()), 8)
    );
    let claimed: Vec<_> = a.unwrap().into_iter().chain(b.unwrap()).collect();
    assert_eq!(claimed.len(), 5);
    let ordinary: Vec<_> = claimed
        .into_iter()
        .filter(|intent| intent.claim.company == production.company)
        .collect();
    assert_eq!(ordinary.len(), 1);
    worker
        .process(ordinary.into_iter().next().unwrap())
        .await
        .unwrap();
    assert!(
        worker
            .claim(MessageIntentWorkerId(Uuid::new_v4()), 8)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn sandbox_auth_room_roster_audits_the_local_subject_and_actual_operator() {
    use crate::application::ports::channel::RoomRosterChange;

    let source = Fixture::new().await;
    let p = &source.persistence;
    let operator = source.target.actor;
    let original = PrincipalId::new(source.principal(operator.user_id()).await);
    let room = Box::pin(setup(&source, Some(original), "roster-audit")).await;
    let author = room.author.unwrap();
    ChannelPersistence::change_room_roster(
        p,
        operator,
        room.company.as_uuid(),
        room.id,
        RoomRosterChange::Remove(author),
    )
    .await
    .unwrap();
    let events: Vec<(String, String, Uuid, String, Uuid, bool)> = sqlx::query_as(
        "SELECT event.transition_kind,event.principal_kind,event.principal_id,event.actor_kind,actor.user_id,
                event.principal_label=subject.display_label AND event.actor_label=actor.display_label
           FROM department_administration_events AS event
           JOIN principals AS actor ON actor.company_id=event.company_id AND actor.id=event.actor_principal_id
           JOIN principals AS subject ON subject.company_id=event.company_id AND subject.id=event.principal_id
          WHERE event.company_id=$1 AND event.channel_id=$2 AND event.principal_id=$3
          ORDER BY event.transition_kind",
    ).bind(room.company.as_uuid()).bind(room.id).bind(author.as_uuid()).fetch_all(p.pool()).await.unwrap();
    assert_eq!(
        events,
        ["room_member_added", "room_member_removed"].map(|kind| (
            kind.to_owned(),
            "standin".to_owned(),
            author.as_uuid(),
            "person".to_owned(),
            operator.user_id(),
            true,
        ))
    );
    let error = sqlx::query(
        "INSERT INTO department_administration_events(company_id,operation_id,principal_id,principal_kind,
            principal_label,department_id,department_label,transition_kind,actor_kind,actor_principal_id,
            actor_label,acting_role,channel_id,channel_label)
         SELECT company_id,gen_random_uuid(),$4,principal_kind,principal_label,department_id,department_label,
                transition_kind,actor_kind,actor_principal_id,actor_label,acting_role,channel_id,channel_label
           FROM department_administration_events WHERE company_id=$1 AND channel_id=$2 AND principal_id=$3
            AND transition_kind='room_member_removed'",
    ).bind(room.company.as_uuid()).bind(room.id).bind(author.as_uuid()).bind(original.as_uuid())
        .execute(p.pool()).await.unwrap_err();
    assert_eq!(
        error
            .as_database_error()
            .and_then(|error| error.constraint()),
        Some("department_administration_events_standin_scope")
    );
}

#[tokio::test]
async fn sandbox_worker_fairness_room_activation_reservation_survives_lease_expiry() {
    Box::pin(verify_race(false)).await;
    Box::pin(verify_race(true)).await;
}
