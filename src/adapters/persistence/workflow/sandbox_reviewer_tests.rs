use super::*;
use crate::{
    adapters::protocols::email::EmailRenderer,
    application::{
        ports::sandbox::{CreateSandbox, SandboxPersistence},
        transport::{DeliveryComposer, TransportRenderers},
        workflow::{
            WorkflowService,
            binding::BindingRunAs,
            lifecycle::{
                StatedConfiguration, WorkflowDefinitions, prepared_configuration,
                provisioned_activation,
            },
            message_admission::{MessageAdmissions, MessageIntentWorkerId},
            sandbox_control::{
                SandboxController, SandboxDecision, SandboxDecisionStore, SandboxInject,
            },
        },
    },
    entities::{access_level::AccessLevel, company::SandboxKind, transport::PrincipalId},
};

#[derive(Clone, Copy)]
enum Selection {
    Explicit,
    FrozenRole,
    FollowedRole,
}

#[tokio::test]
async fn sandbox_identity_park_records_standin_review_without_email_or_opt_out() {
    check_reviewers(Selection::Explicit).await;
}

#[tokio::test]
async fn sandbox_identity_role_admission_parks_only_the_mapped_holder_in_both_review_modes() {
    check_reviewers(Selection::FrozenRole).await;
    check_reviewers(Selection::FollowedRole).await;
}

#[tokio::test]
async fn sandbox_identity_controlled_review_replays_one_submission_and_successor() {
    use crate::{adapters::http::routes::SandboxControlHarness, infra::workflow::WorkflowEngine};
    use axum::http::StatusCode;

    let (binding, scope, standin) = Box::pin(check_reviewers(Selection::Explicit)).await;
    let actor = binding.target.actor;
    let p = &binding.fixture.persistence;
    let (decision, revision, artifact): (Uuid, i64, String) = sqlx::query_as(
        "SELECT id,revision,proposal_digest FROM workflow_decisions WHERE company_id=$1 AND run_id=$2",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).fetch_one(p.pool()).await.unwrap();
    let request = |reviewer, revision| SandboxDecision {
        company: scope.company,
        decision: DecisionId(decision),
        reviewer,
        key: DecisionCommandKey::parse("controlled-review").unwrap(),
        revision,
        artifact: artifact.clone(),
        choice: "accept".into(),
        feedback: "Accepted by local reviewer".into(),
        data: json!("acknowledged"),
        content_level: AccessLevel::PUBLIC,
    };
    assert!(matches!(
        p.submit_sandbox_decision(
            SandboxController::Operator(actor),
            request(PrincipalId::new(Uuid::new_v4()), revision)
        )
        .await,
        Err(AppError::NotFound(_))
    ));
    let reviewer = PrincipalId::new(standin);
    assert!(matches!(
        p.submit_sandbox_decision(
            SandboxController::Operator(actor),
            request(reviewer, revision + 1)
        )
        .await,
        Err(AppError::Conflict(_))
    ));
    probe_decision_event_scope(p).await;
    let router = SandboxControlHarness::new(p, WorkflowEngine::for_tests(p.clone()).services());
    let path = format!(
        "/api/companies/{}/sandbox/decisions/{decision}",
        scope.company.as_uuid()
    );
    let payload = json!({
        "reviewer":reviewer.as_uuid(),"command_key":"controlled-review","revision":revision,
        "artifact":artifact,"choice":"accept","feedback":"Accepted by local reviewer",
        "data":"acknowledged","content_level":0
    });
    assert_eq!(
        router.submit(&path, None, payload.clone()).await.0,
        StatusCode::UNAUTHORIZED
    );
    let mut excess = payload.clone();
    excess["content_level"] = json!(4);
    let denied = router.submit(&path, Some(actor.user_id()), excess).await;
    assert_ne!(denied.0, StatusCode::OK, "{}", denied.1);
    let (desk, runtime_seat, executions): (Uuid, Uuid, i64) = sqlx::query_as(
        "SELECT run.channel_id,run.actor_standin_principal_id,
                (SELECT count(*) FROM workflow_executions WHERE company_id=run.company_id AND run_id=run.id)
           FROM workflow_runs AS run WHERE run.company_id=$1 AND run.id=$2",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).fetch_one(p.pool()).await.unwrap();
    assert_ne!(runtime_seat, standin);
    let revoked = sqlx::query(
        "DELETE FROM channel_principal_grants WHERE company_id=$1 AND channel_id=$2
          AND principal_id=$3 AND capability='view'",
    )
    .bind(scope.company.as_uuid())
    .bind(desk)
    .bind(standin)
    .execute(p.pool())
    .await
    .unwrap();
    assert_eq!(revoked.rows_affected(), 1);
    assert_eq!(
        router
            .submit(&path, Some(actor.user_id()), payload.clone())
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let (unsubmitted, successors, events): (bool, i64, i64) = sqlx::query_as(
        "SELECT submitted_at IS NULL,
                (SELECT count(*) FROM workflow_executions WHERE company_id=$1 AND run_id=decision.run_id),
                (SELECT count(*) FROM workflow_run_events WHERE company_id=$1 AND run_id=decision.run_id
                  AND event_kind='decision_submitted')
           FROM workflow_decisions AS decision WHERE company_id=$1 AND id=$2",
    ).bind(scope.company.as_uuid()).bind(decision).fetch_one(p.pool()).await.unwrap();
    assert_eq!((unsubmitted, successors, events), (true, executions, 0));
    let denied_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sandbox_control_receipts WHERE company_id=$1 AND target_decision_id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(decision)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(denied_count, 0);
    grant_desk_view(p, scope.company, desk, standin).await;
    let (first, second) = tokio::join!(
        router.submit(&path, Some(actor.user_id()), payload.clone()),
        router.submit(&path, Some(actor.user_id()), payload.clone()),
    );
    assert_eq!(first.0, StatusCode::OK, "{}", first.1);
    assert_eq!(second.0, StatusCode::OK, "{}", second.1);
    assert_ne!(first.1["replayed"], second.1["replayed"]);
    assert!(first.1["successor_execution_id"].is_string());
    assert_eq!(
        first.1["successor_execution_id"],
        second.1["successor_execution_id"]
    );
    let (recorded, operator, event_reviewer, exact_receipt, responses): (
        Uuid,
        Uuid,
        Uuid,
        bool,
        i64,
    ) = sqlx::query_as(
        "SELECT decision.submitted_by,receipt.operator_user_id,event.actor_standin_principal_id,
                event.sandbox_control_id=receipt.id AND event.decision_id IS NULL,
                (SELECT count(*) FROM workflow_run_events WHERE company_id=decision.company_id
                 AND run_id=decision.run_id AND event_kind='decision_submitted')
          FROM workflow_decisions AS decision JOIN sandbox_control_receipts AS receipt
            ON receipt.company_id=decision.company_id AND receipt.id=decision.sandbox_control_id
          JOIN workflow_run_events AS event ON event.company_id=decision.company_id
            AND event.run_id=decision.run_id AND event.execution_id=decision.execution_id
            AND event.event_kind='decision_submitted'
          WHERE decision.company_id=$1 AND decision.id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(decision)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        (recorded, operator, event_reviewer, exact_receipt, responses),
        (standin, actor.user_id(), standin, true, 1)
    );
}

async fn probe_decision_event_scope(p: &PostgresPersistence) {
    // Both forged inserts run inside the real accepted submission's transaction, so the
    // same-transaction requirement alone would accept them.
    sqlx::raw_sql(
        "CREATE FUNCTION test_probe_decision_event_scope() RETURNS trigger LANGUAGE plpgsql AS $$
        DECLARE other uuid; origin uuid; violated text; conflicting_reviewer boolean;
        BEGIN
            IF pg_trigger_depth()>1 THEN RETURN NEW; END IF;
            SELECT principal_id INTO STRICT other FROM sandbox_standins
              WHERE company_id=NEW.company_id AND principal_id<>NEW.actor_standin_principal_id;
            SELECT origin_sandbox_control_id INTO STRICT origin FROM workflow_runs
              WHERE company_id=NEW.company_id AND id=NEW.run_id;
            IF origin IS NULL OR origin=NEW.sandbox_control_id THEN
                RAISE EXCEPTION 'test needs an unrelated accepted receipt';
            END IF;
            FOREACH conflicting_reviewer IN ARRAY ARRAY[true,false] LOOP
                BEGIN
                    INSERT INTO workflow_run_events(company_id,run_id,sequence,event_kind,execution_id,
                                                    actor_standin_principal_id,sandbox_control_id)
                    VALUES(NEW.company_id,NEW.run_id,NEW.sequence+1000,NEW.event_kind,NEW.execution_id,
                           CASE WHEN conflicting_reviewer THEN other ELSE NEW.actor_standin_principal_id END,
                           CASE WHEN conflicting_reviewer THEN NEW.sandbox_control_id ELSE origin END);
                    RAISE EXCEPTION 'expected the sandbox decision audit scope guard';
                EXCEPTION WHEN check_violation THEN
                    GET STACKED DIAGNOSTICS violated=CONSTRAINT_NAME;
                    IF violated<>'workflow_run_event_sandbox_decision_scope' THEN RAISE; END IF;
                END;
            END LOOP;
            RETURN NEW;
        END $$;
        CREATE TRIGGER zzz_test_probe_decision_event_scope BEFORE INSERT ON workflow_run_events
            FOR EACH ROW WHEN(NEW.event_kind='decision_submitted')
            EXECUTE FUNCTION test_probe_decision_event_scope();",
    )
    .execute(p.pool())
    .await
    .unwrap();
}

async fn check_reviewers(selection: Selection) -> (BindingFixture, ActivationRequest, Uuid) {
    let (fixture, standin) = review_sandbox().await;
    let creator = fixture.target.actor.user_id();
    let (source, desk) = review_definition(&fixture, standin, selection).await;
    let mut author = PrincipalId::new(standin);
    if matches!(selection, Selection::Explicit) {
        let p = &fixture.persistence;
        let company = fixture.target.company;
        let different: Uuid = sqlx::query_scalar(
            "SELECT principal_id FROM sandbox_standins WHERE company_id=$1 AND principal_id<>$2",
        )
        .bind(company.as_uuid())
        .bind(standin)
        .fetch_one(p.pool())
        .await
        .unwrap();
        let root = p.test_root_unit(company.as_uuid()).await;
        sqlx::query("INSERT INTO department_members(company_id,department_id,principal_id,access_level) VALUES($1,$2,$3,3)")
            .bind(company.as_uuid()).bind(root).bind(different).execute(p.pool()).await.unwrap();
        sqlx::query("INSERT INTO department_roles(company_id,department_id,principal_id,role) VALUES($1,$2,$3,'admin')")
            .bind(company.as_uuid()).bind(root).bind(different).execute(p.pool()).await.unwrap();
        sqlx::query("UPDATE channels SET access_mode='members' WHERE company_id=$1 AND id=$2")
            .bind(company.as_uuid())
            .bind(desk)
            .execute(p.pool())
            .await
            .unwrap();
        grant_desk_view(p, company, desk, different).await;
        grant_desk_view(p, company, desk, standin).await;
        sqlx::query("INSERT INTO channel_principal_grants(company_id,channel_id,principal_id,capability,provenance)
            VALUES($1,$2,$3,'participate','configured_allowlist')")
            .bind(company.as_uuid()).bind(desk).bind(different).execute(p.pool()).await.unwrap();
        author = PrincipalId::new(different);
    }
    let association = RelatedAssociation::Channel(RelatedChannelId::new(desk));
    let binding = sandbox_binding(fixture, source, association, author).await;
    let scope = admit_review_binding(&binding, desk, author, "standin-review").await;
    let persistence = &binding.fixture.persistence;
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(Arc::new(EmailRenderer::new("agents.test")))
            .unwrap(),
    );
    let notices = DecisionNotices::new(
        DeliveryComposer::new(renderers, Arc::new(persistence.clone())),
        "https://agents.test",
        "agents.test",
    );
    assert!(
        persistence
            .park_decision(scope, &notices)
            .await
            .unwrap()
            .is_some()
    );
    assert_review_facts(persistence, scope, creator, standin, selection).await;
    (binding, scope, standin)
}

async fn grant_desk_view(p: &PostgresPersistence, company: CompanyId, desk: Uuid, principal: Uuid) {
    sqlx::query("INSERT INTO channel_principal_grants(company_id,channel_id,principal_id,capability,provenance)
        VALUES($1,$2,$3,'view','configured_allowlist')")
        .bind(company.as_uuid()).bind(desk).bind(principal).execute(p.pool()).await.unwrap();
}

async fn admit_review_binding(
    binding: &BindingFixture,
    desk: Uuid,
    author: PrincipalId,
    key: &str,
) -> ActivationRequest {
    let persistence = &binding.fixture.persistence;
    let actor = binding.target.actor;
    let sandbox = binding.target.company;
    let threads =
        crate::adapters::persistence::test_support::thread_use_cases(persistence, "agents.test");
    let accepted = threads
        .inject_sandbox(
            persistence,
            SandboxController::Operator(actor),
            SandboxInject {
                company: sandbox,
                target: AddressTarget::Desk(desk),
                author,
                target_thread_id: None,
                reply_to: None,
                subject: Some("Review request".into()),
                body: "Review the incoming request".into(),
                content_level: AccessLevel::PUBLIC,
                mentions: Vec::new(),
                key: IdempotencyKey::parse(key).unwrap(),
            },
        )
        .await
        .unwrap();
    assert!(accepted.accepted, "{:?}", accepted.rejection);
    let service = WorkflowService::new(
        persistence.clone(),
        persistence.clone(),
        persistence.clone(),
        persistence.clone(),
        Preflight,
    );
    let messages = MessageAdmissions::new(persistence.clone(), service, persistence.clone());
    let claimed = messages
        .claim(MessageIntentWorkerId(Uuid::new_v4()), 8)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    messages
        .process(claimed.into_iter().next().unwrap())
        .await
        .unwrap();
    let (run, execution, job): (Uuid, Uuid, Uuid) = sqlx::query_as(
        "SELECT run.id,execution.id,job.id FROM workflow_runs AS run
          JOIN workflow_executions AS execution ON execution.company_id=run.company_id AND execution.run_id=run.id
          JOIN background_tasks AS job ON job.company_id=execution.company_id AND job.workflow_execution_id=execution.id
         WHERE run.company_id=$1 AND run.binding_id=$2",
    ).bind(sandbox.as_uuid()).bind(binding.target.binding.as_uuid()).fetch_one(persistence.pool()).await.unwrap();
    ActivationRequest {
        company: sandbox,
        run: RunId::new(run),
        execution: ExecutionId::new(execution),
        job: WorkflowJobId(job),
    }
}

async fn review_sandbox() -> (Fixture, Uuid) {
    let mut fixture = Fixture::new().await;
    let creator = fixture.target.actor.user_id();
    let original = fixture.principal(creator).await;
    crate::adapters::persistence::workflow::tests::message_tests::support::verify_email(
        &fixture, creator,
    )
    .await;
    let operator = crate::adapters::persistence::workflow::tests::message_tests::support::member(
        &fixture, "admin",
    )
    .await;
    sqlx::query(
        "UPDATE department_members SET access_level=3 WHERE company_id=$1 AND root_user_id=$2",
    )
    .bind(fixture.target.company.as_uuid())
    .bind(operator)
    .execute(fixture.persistence.pool())
    .await
    .unwrap();
    let (company, _) = fixture
        .persistence
        .create_sandbox(&CreateSandbox {
            source: fixture.target.company,
            creator,
            kind: SandboxKind::Interactive,
            label: "Review sandbox".into(),
            ttl: chrono::Duration::minutes(30),
            ceiling: AccessLevel::L3,
        })
        .await
        .unwrap();
    let sandbox = CompanyId::new(company.id);
    let standin = fixture
        .persistence
        .create_standin(sandbox, PrincipalId::new(original))
        .await
        .unwrap()
        .as_uuid();
    let other = fixture.principal(operator).await;
    fixture
        .persistence
        .create_standin(sandbox, PrincipalId::new(other))
        .await
        .unwrap();
    sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=$1")
        .bind(company.id)
        .execute(fixture.persistence.pool())
        .await
        .unwrap();
    assert!(matches!(
        fixture
            .persistence
            .company_access(operator, company.id)
            .await
            .unwrap()
            .map(|access| access.access_level),
        Some(AccessLevel::L3)
    ));
    fixture.target.company = sandbox;
    (fixture, standin)
}

async fn review_definition(
    fixture: &Fixture,
    standin: Uuid,
    selection: Selection,
) -> (Value, Uuid) {
    let mut source = decision_source(&[standin]);
    source["input_schema"] = crate::application::workflow::triggers::MessageTriggerInput::schema();
    if !matches!(selection, Selection::Explicit) {
        source["steps"]["start"]["with"]["reviewers"] = json!({"literal":["admin"]});
        if matches!(selection, Selection::FollowedRole) {
            source["steps"]["start"]["with"]["reviewers_follow_role"] = json!({"literal":true});
        }
    }
    let company = fixture.target.company.as_uuid();
    let root = fixture.persistence.test_root_unit(company).await;
    sqlx::query("INSERT INTO department_members(company_id,department_id,principal_id,access_level) SELECT company_id,$2,$3,access_level_ceiling FROM sandbox_companies WHERE company_id=$1")
        .bind(company).bind(root).bind(standin).execute(fixture.persistence.pool()).await.unwrap();
    sqlx::query("INSERT INTO department_roles(company_id,department_id,principal_id,role) VALUES($1,$2,$3,'admin')")
        .bind(company).bind(root).bind(standin).execute(fixture.persistence.pool()).await.unwrap();
    let desk = crate::adapters::persistence::test_support::create_channel(
        &fixture.persistence,
        company,
        crate::application::ports::channel::ChannelWrite {
            name: "Review desk".into(),
            slug: "review-desk".into(),
            department_id: Some(crate::entities::department::DepartmentId::new(root)),
            enabled: true,
            participant_emails: Some(vec!["@public".into()]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    (source, desk.id)
}

async fn sandbox_binding(
    fixture: Fixture,
    source: Value,
    association: RelatedAssociation,
    standin: PrincipalId,
) -> BindingFixture {
    let binding = BindingFixture::from_fixture(fixture, source).await;
    let p = &binding.fixture.persistence;
    let bundle = p
        .selectable_version(binding.target.company, binding.version)
        .await
        .unwrap()
        .unwrap();
    let prepared = prepared_configuration(
        binding.target,
        association,
        None,
        bundle,
        StatedConfiguration {
            params: json!({}),
            resources: None,
            run_as: BindingRunAs::StandIn(standin),
            message_trigger: Some(crate::domain::workflow::MessageTrigger::Any),
        },
    )
    .unwrap();
    p.save_binding(prepared).await.unwrap();
    let saved = p
        .binding(binding.target.company, binding.target.binding)
        .await
        .unwrap()
        .unwrap();
    p.save_binding(provisioned_activation(binding.target.actor, &saved, true).unwrap())
        .await
        .unwrap();
    binding
}

async fn assert_review_facts(
    persistence: &PostgresPersistence,
    scope: ActivationRequest,
    creator: Uuid,
    standin: Uuid,
    selection: Selection,
) {
    let company = scope.company.as_uuid();
    type ReviewerFact = (Uuid, bool, bool, Option<Uuid>, Option<Uuid>);
    let facts: Vec<ReviewerFact> = sqlx::query_as(
        "SELECT principal_id,sandbox_standin,notice_opted_out,notice_delivery_id,notice_event_id
         FROM workflow_decision_reviewers WHERE company_id=$1",
    )
    .bind(company)
    .fetch_all(persistence.pool())
    .await
    .unwrap();
    assert_eq!(facts, vec![(standin, true, false, None, None)]);
    let counts: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM message_deliveries WHERE company_id=$1),
                (SELECT count(*) FROM notification_events WHERE company_id=$1)",
    )
    .bind(company)
    .fetch_one(persistence.pool())
    .await
    .unwrap();
    assert_eq!(counts, (0, 0));
    let derived: (i16,i16) = sqlx::query_as(
        "SELECT knowledge_ceiling::smallint,content_level::smallint FROM workflow_runs WHERE company_id=$1 AND id=$2",
    ).bind(company).bind(scope.run.as_uuid()).fetch_one(persistence.pool()).await.unwrap();
    assert_eq!(derived, (3, 0));

    if matches!(selection, Selection::FollowedRole) {
        let saved: Value = sqlx::query_scalar(
            "SELECT content FROM workflow_reviewer_assignments WHERE company_id=$1",
        )
        .bind(company)
        .fetch_one(persistence.pool())
        .await
        .unwrap();
        let assignment =
            crate::application::workflow::reviewer_assignment::ReviewerAssignment::decode(
                &serde_json::to_vec(&saved).unwrap(),
            )
            .unwrap();
        assert_eq!(assignment.reviewers.len(), 1);
        assert_eq!(assignment.reviewers[0].principal_id.as_uuid(), standin);
        assert!(assignment.reviewers[0].notice_event_id.is_none());
        assert!(assignment.reviewers[0].notice_assignment_revision.is_none());
    }
    assert_ordinary_submission_refused(persistence, scope, creator).await;
}

async fn assert_ordinary_submission_refused(
    persistence: &PostgresPersistence,
    scope: ActivationRequest,
    creator: Uuid,
) {
    let decision = DecisionId(
        sqlx::query_scalar("SELECT id FROM workflow_decisions WHERE company_id=$1 AND run_id=$2")
            .bind(scope.company.as_uuid())
            .bind(scope.run.as_uuid())
            .fetch_one(persistence.pool())
            .await
            .unwrap(),
    );
    let actor = WorkflowActor::authenticated(creator).unwrap();
    let view = persistence
        .read_decision(scope.company, actor, decision)
        .await
        .unwrap();
    let refused = persistence
        .submit_decision(SubmitDecision {
            company: scope.company,
            actor,
            decision,
            command_key: DecisionCommandKey::parse("ordinary-decision").unwrap(),
            expected_revision: view.revision,
            expected_artifact: view.artifact_digest,
            choice: "accept".into(),
            feedback: String::new(),
            data: json!("acknowledged"),
            teach: None,
        })
        .await;
    assert!(matches!(refused, Err(AppError::NotFound(_))));
    assert_eq!(
        persistence
            .read_decision(scope.company, actor, decision)
            .await
            .unwrap()
            .state,
        "waiting"
    );
}

#[path = "sandbox_visibility_tests.rs"]
mod visibility;
