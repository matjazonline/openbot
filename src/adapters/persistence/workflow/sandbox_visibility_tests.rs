use super::*;
use crate::{
    application::{
        attention::{AttentionListRequest, AttentionUseCases},
        company_load::{CompanyLoadQuery, CompanyLoadReader},
        notification::NotificationPersistence,
        run_counts::RunCountsReader,
        services::{
            dashboard_snapshot::DashboardPersistence,
            model_usage::{ModelUsageStore, UsageGrouping, UsageQuery, UsageScope},
        },
    },
    entities::{
        attention::AttentionView, dashboard::DashboardWindow, notification::NotificationId,
        run_counts::RunCountSnapshot, user::Viewer,
    },
};

#[tokio::test]
async fn sandbox_visibility_activity_uses_current_scope_and_production_rollups() {
    let fixture = Fixture::new().await;
    let production = fixture.target.company;
    let owner = fixture.target.actor.user_id();
    let production_person = fixture.principal(owner).await;
    let (sandbox, _) = fixture
        .persistence
        .create_sandbox(&CreateSandbox {
            source: production,
            creator: owner,
            kind: SandboxKind::Interactive,
            label: "Activity sandbox".into(),
            ttl: chrono::Duration::minutes(20),
            ceiling: AccessLevel::PUBLIC,
        })
        .await
        .unwrap();
    let sandbox = CompanyId::new(sandbox.id);
    let standin = fixture
        .persistence
        .create_standin(sandbox, PrincipalId::new(production_person))
        .await
        .unwrap();
    sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=$1")
        .bind(sandbox.as_uuid())
        .execute(fixture.persistence.pool())
        .await
        .unwrap();
    let (fixture, production_run) = admit(fixture, production, production_person).await;
    let (fixture, sandbox_run) = admit(fixture, sandbox, standin.as_uuid()).await;
    let p = &fixture.persistence;
    let sandbox_person = fixture.principal(owner).await;
    assert_ne!(production_person, sandbox_person);
    check_report_filters(p, production_run, sandbox_run, owner).await;
    check_notifications(
        p,
        production,
        sandbox,
        owner,
        production_person,
        sandbox_person,
    )
    .await;
    check_work(p, production_run, sandbox_run, owner).await;
}

async fn counts_for_run(
    p: &PostgresPersistence,
    scope: ActivationRequest,
    viewer: Uuid,
) -> RunCountSnapshot {
    let channel: Option<Uuid> =
        sqlx::query_scalar("SELECT channel_id FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(scope.company.as_uuid())
            .bind(scope.run.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    p.run_counts(scope.company.as_uuid(), channel.as_slice(), viewer)
        .await
        .unwrap()
}

async fn admit(
    mut fixture: Fixture,
    company: CompanyId,
    reviewer: Uuid,
) -> (Fixture, ActivationRequest) {
    fixture.target.company = company;
    if sqlx::query_scalar::<_, bool>("SELECT NOT company_is_production($1)")
        .bind(company.as_uuid())
        .fetch_one(fixture.persistence.pool())
        .await
        .unwrap()
    {
        let (source, desk) = review_definition(&fixture, reviewer, Selection::Explicit).await;
        let author = PrincipalId::new(reviewer);
        let binding = sandbox_binding(
            fixture,
            source,
            RelatedAssociation::Channel(RelatedChannelId::new(desk)),
            author,
        )
        .await;
        let scope = admit_review_binding(&binding, desk, author, "visibility").await;
        return (binding.fixture, scope);
    }
    let admission = AdmissionFixture::with_binding(
        BindingFixture::from_fixture(fixture, decision_source(&[reviewer])).await,
    )
    .await;
    let command = admission
        .prepare(admission.request("visibility", admission.manual()))
        .await;
    admission.persistence().admit(&command).await.unwrap();
    let job = sqlx::query_scalar("SELECT id FROM background_tasks WHERE workflow_execution_id=$1")
        .bind(command.first_execution_id().as_uuid())
        .fetch_one(admission.persistence().pool())
        .await
        .unwrap();
    (
        admission.binding.fixture,
        ActivationRequest {
            company,
            run: command.proposed_run_id(),
            execution: command.first_execution_id(),
            job: WorkflowJobId(job),
        },
    )
}

async fn check_report_filters(
    p: &PostgresPersistence,
    production: ActivationRequest,
    sandbox: ActivationRequest,
    owner: Uuid,
) {
    for (scope, model) in [(production, "production-calls"), (sandbox, "sandbox-calls")] {
        assert_eq!(
            sqlx::query(
                "WITH usage_agent AS (
                   INSERT INTO agents(id,company_id,name,slug,created_by)
                   VALUES (gen_random_uuid(),$1,'Usage agent','usage-agent',
                     '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"System\"}') RETURNING id
                 )
                 INSERT INTO model_usage_calls(company_id,request_id,task_id,agent_id,workflow_id,version_id,run_id,
                   execution_id,root_run_id,provider,model,reserved_input,reserved_output)
                 SELECT run.company_id,gen_random_uuid(),$3,usage_agent.id,run.workflow_id,run.version_id,
                   run.id,$4,run.id,'openai',$5,100,10
                 FROM workflow_runs AS run CROSS JOIN usage_agent WHERE run.company_id=$1 AND run.id=$2",
            ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.job.0)
                .bind(scope.execution.as_uuid()).bind(model).execute(p.pool()).await.unwrap().rows_affected(), 1
        );
        assert_eq!(counts_for_run(p, scope, owner).await.company.pending, 1);
    }
    let report = |company: CompanyId| UsageQuery {
        scope: UsageScope {
            company: company.as_uuid(),
            actor: owner,
        },
        start: chrono::Utc::now() - chrono::Duration::minutes(10),
        end: chrono::Utc::now() + chrono::Duration::minutes(1),
        grouping: UsageGrouping::Model,
        agent: None,
        workflow: None,
        unit: None,
        archived: crate::entities::department::ArchivedUnits::Exclude,
    };
    let production_report = p.usage_report(report(production.company)).await.unwrap();
    assert_eq!(production_report.scanned_calls, 1);
    assert_eq!(
        production_report.groups[0].model.as_ref().unwrap().as_str(),
        "production-calls"
    );
    assert!(matches!(
        p.usage_report(report(sandbox.company)).await,
        Err(AppError::NotFound(_))
    ));
    let dashboard = p
        .dashboard_snapshot(None, DashboardWindow::last_hour())
        .await
        .unwrap();
    assert_eq!(dashboard.tasks.total(), 1);
    assert_eq!(
        dashboard
            .outstanding
            .iter()
            .map(|task| task.id)
            .collect::<Vec<_>>(),
        [production.job.0],
    );
    let companies = p
        .company_loads(CompanyLoadQuery {
            search: None,
            limit: 10,
            offset: 0,
        })
        .await
        .unwrap();
    assert_eq!(companies.len(), 1);
    assert_eq!(companies[0].id, production.company.as_uuid());
    assert_eq!(companies[0].active_runs.0, 1);
}

async fn notification(
    p: &PostgresPersistence,
    company: CompanyId,
    owner: Uuid,
    recipient: Uuid,
) -> NotificationId {
    let notification = sqlx::query_scalar(
        "WITH event AS (
           INSERT INTO notification_events(company_id,source_kind,source_id,action_kind,source_generation)
           VALUES ($1,'delivery',gen_random_uuid(),'delivery_failure',1)
           RETURNING id,source_kind,source_id,action_kind,source_generation
         )
         INSERT INTO notifications(company_id,recipient_user_id,recipient_principal_id,event_id,
           source_kind,source_id,action_kind,source_generation)
         SELECT $1,$2,$3,event.id,event.source_kind,event.source_id,event.action_kind,event.source_generation
         FROM event RETURNING id",
    ).bind(company.as_uuid()).bind(owner).bind(recipient).fetch_one(p.pool()).await.unwrap();
    NotificationId::new(notification)
}

async fn check_notifications(
    p: &PostgresPersistence,
    production: CompanyId,
    sandbox: CompanyId,
    owner: Uuid,
    production_person: Uuid,
    sandbox_person: Uuid,
) {
    let real = notification(p, production, owner, production_person).await;
    let simulated = notification(p, sandbox, owner, sandbox_person).await;
    let page = p
        .list_notifications(
            production.as_uuid(),
            owner,
            PrincipalId::new(production_person),
            &[],
        )
        .await
        .unwrap();
    assert_eq!(
        page.items
            .iter()
            .map(|notice| notice.id)
            .collect::<Vec<_>>(),
        [real]
    );
    assert_eq!(
        p.notification_company_for_user(owner, real).await.unwrap(),
        Some(production.as_uuid())
    );
    assert_eq!(
        p.notification_company_for_user(owner, simulated)
            .await
            .unwrap(),
        None
    );
}

async fn check_work(
    p: &PostgresPersistence,
    production: ActivationRequest,
    sandbox: ActivationRequest,
    owner: Uuid,
) {
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(Arc::new(EmailRenderer::new("agents.test")))
            .unwrap(),
    );
    let notices = DecisionNotices::new(
        DeliveryComposer::new(renderers, Arc::new(p.clone())),
        "https://agents.test",
        "agents.test",
    );
    let shared = Arc::new(p.clone());
    let attention = AttentionUseCases::new(
        shared.clone(),
        shared.clone(),
        shared.clone(),
        shared,
        Arc::new(crate::adapters::monitoring::InMemoryMonitor::new()),
    );
    let viewer = Viewer {
        user_id: owner,
        email: "operator@example.test".into(),
        email_verified_at: None,
    };
    for scope in [production, sandbox] {
        assert!(p.park_decision(scope, &notices).await.unwrap().is_some());
        let counts = counts_for_run(p, scope, owner).await;
        assert_eq!(counts.company.waiting, 1);
        assert_eq!(counts.company.pending, 0);
        let work = attention
            .list(
                &viewer,
                scope.company.as_uuid(),
                AttentionListRequest {
                    view: AttentionView::TeamWork,
                    cursor: None,
                    limit: None,
                    department: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            work.page
                .items
                .iter()
                .map(|item| item.run_id)
                .collect::<Vec<_>>(),
            [Some(scope.run.as_uuid())]
        );
    }
}
