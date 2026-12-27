use super::*;
use crate::application::integrations::{
    execute::{AuthenticatedExecution, AuthenticatedTransports},
    private::{InjectionMethod, TypedInjection},
    renewal::ResolutionResult,
};
use async_trait::async_trait;
use tokio::sync::Notify;
#[path = "native_portability.rs"]
mod native_portability;
#[path = "projection.rs"]
mod projection;
#[path = "wire.rs"]
mod wire;

#[derive(Clone)]
pub(super) enum Delivery {
    Accepted,
    Uncertain,
    PreparationUnavailable,
    Wait {
        started: Arc<Notify>,
        release: Arc<Notify>,
    },
}
pub(super) struct ScriptedTransport {
    expected: SecretString,
    method: &'static str,
    pub(super) preparations: Arc<AtomicUsize>,
    pub(super) calls: Arc<AtomicUsize>,
    closes: Arc<AtomicUsize>,
    delivery: Delivery,
    observed: Arc<std::sync::Mutex<Vec<Value>>>,
}
impl ScriptedTransport {
    pub(super) fn new(secret: &str, method: &'static str, delivery: Delivery) -> Arc<Self> {
        Arc::new(Self {
            expected: SecretString::from(secret.to_owned()),
            method,
            preparations: Arc::new(AtomicUsize::new(0)),
            calls: Arc::new(AtomicUsize::new(0)),
            closes: Arc::new(AtomicUsize::new(0)),
            delivery,
            observed: Arc::new(std::sync::Mutex::new(Vec::new())),
        })
    }
    pub(super) fn observed_requests(&self) -> Vec<Value> {
        self.observed.lock().unwrap().clone()
    }
}
#[async_trait]
impl AuthenticatedTransports for ScriptedTransport {
    fn mcp_destination(&self, _: &ApprovedDestination) -> integration::IntegrationResult<()> {
        Err(integration::IntegrationError::Denied)
    }
    async fn discover_mcp(
        &self,
        _: &OwnerDiscoveryContext,
        _: TypedInjection,
        _: crate::application::services::mcp_client::McpPreparation,
    ) -> ResolutionResult<Box<dyn discovery::PreparedCatalog>> {
        Err(integration::IntegrationError::Denied.into())
    }
    async fn verify_google_spreadsheets(
        &self,
        _: &ApprovedDestination,
        _: &[integration::SpreadsheetId],
        _: TypedInjection,
        _: crate::application::services::mcp_client::McpPreparation,
    ) -> ResolutionResult<Vec<integration::VerifiedSpreadsheet>> {
        Err(integration::IntegrationError::Denied.into())
    }
    fn http_url(&self, i: &AuthorizedInvocation) -> integration::IntegrationResult<url::Url> {
        let origin = HttpOrigin::parse(i.authorization.destination.as_str())
            .map_err(|_| integration::IntegrationError::Invalid)?;
        let request = HttpRequest::parse(i.arguments.value())
            .map_err(|_| integration::IntegrationError::Invalid)?;
        crate::adapters::guarded_http::request_url(&origin, &request)
            .map_err(|_| integration::IntegrationError::Invalid)
    }
    async fn prepare_http(
        &self,
        invocation: &AuthorizedInvocation,
        _: &ExecutionContext,
        injection: TypedInjection,
    ) -> ResolutionResult<Box<dyn PreparedBusinessCall>> {
        self.preparations.fetch_add(1, Ordering::SeqCst);
        self.observed
            .lock()
            .unwrap()
            .push(invocation.arguments.value().clone());
        assert_eq!(
            injection.value.expose_secret(),
            self.expected.expose_secret()
        );
        match injection.method {
            InjectionMethod::Bearer => assert_eq!(self.method, "bearer"),
            InjectionMethod::ApiKeyHeader(header) => assert_eq!(self.method, header),
            InjectionMethod::Basic => assert_eq!(self.method, "basic"),
        }
        match &self.delivery {
            Delivery::PreparationUnavailable => {
                return Err(integration::IntegrationError::Unavailable.into());
            }
            Delivery::Wait { started, release } => {
                started.notify_one();
                release.notified().await;
            }
            _ => {}
        }
        Ok(Box::new(ScriptedCall {
            calls: self.calls.clone(),
            closes: self.closes.clone(),
            delivery: self.delivery.clone(),
        }))
    }
    async fn prepare_mcp(
        &self,
        _: &AuthorizedInvocation,
        _: &ExecutionContext,
        _: TypedInjection,
        _: crate::application::services::mcp_client::McpPreparation,
    ) -> ResolutionResult<Box<dyn PreparedBusinessCall>> {
        Err(integration::IntegrationError::Invalid.into())
    }
}
struct ScriptedCall {
    calls: Arc<AtomicUsize>,
    closes: Arc<AtomicUsize>,
    delivery: Delivery,
}
#[async_trait]
impl PreparedBusinessCall for ScriptedCall {
    async fn call(&self) -> integration::IntegrationResult<ProviderData> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if matches!(self.delivery, Delivery::Uncertain) {
            return Err(integration::IntegrationError::Unavailable);
        }
        ProviderData::from_redacted(
            json!({"status":200,"headers":{},"body":{"accepted":true,"id":"contact-1"}}),
        )
    }
    async fn close(&self) -> integration::IntegrationResult<()> {
        self.closes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}
pub(super) fn gateway(
    vault: &PostgresVault,
    transport: Arc<ScriptedTransport>,
) -> Arc<dyn ExecutionGateway> {
    Arc::new(AuthenticatedExecution {
        registry: vault.registry.clone(),
        credentials: Arc::new(vault.clone()),
        transports: transport,
    })
}
pub(super) fn runtime(
    setup: &Setup,
    vault: &PostgresVault,
    transport: Arc<ScriptedTransport>,
) -> HttpRuntime {
    HttpRuntime::with_integrations(
        setup.fixture.persistence.clone(),
        HttpDestinationPolicy::default(),
        lease(),
        None,
        gateway(vault, transport),
    )
}
async fn fixture(app: &str) -> (Setup, PostgresVault, integration::ConnectedAccount) {
    let setup = Box::pin(setup("https://api.example.test", Entrance::Http)).await;
    let vault = PostgresVault::new(setup.fixture.persistence.clone());
    let mut input = write("execution", "execution-private-sentinel");
    input.provider = integration::ProviderId::parse(app).unwrap();
    input.config = integration::AuthConfigId::parse(app).unwrap();
    let account = vault
        .create(&owner_for_user(setup.fixture.target.actor.user_id()), input)
        .await
        .unwrap();
    Box::pin(attach_source(
        &setup,
        &vault,
        &account,
        integration::AppId::parse(app).unwrap(),
    ))
    .await;
    (setup, vault, account)
}

#[tokio::test]
async fn integration_gateway_real_host_static_bearer_and_api_key_share_native_receipts() {
    for (app, method) in [("static-bearer", "bearer"), ("static-api-key", "X-API-Key")] {
        let (setup, vault, _) = Box::pin(fixture(app)).await;
        let transport =
            ScriptedTransport::new("execution-private-sentinel", method, Delivery::Accepted);
        let runtime = runtime(&setup, &vault, transport.clone());
        let result = Box::pin(runtime.run(&setup.kind, &setup.claim))
            .await
            .completed_result()
            .unwrap();
        assert_eq!(result["body"]["accepted"], true);
        let counts = action_counts(&setup.fixture).await;
        assert_eq!(
            (counts.dispatches, counts.entries, counts.receipts),
            (1, 1, 1)
        );
        assert_eq!(transport.calls.load(Ordering::SeqCst), 1);
        assert_eq!(transport.closes.load(Ordering::SeqCst), 1);
        let receipt: Value =
            sqlx::query_scalar("SELECT result FROM workflow_action_receipts WHERE company_id=$1")
                .bind(setup.fixture.target.company.as_uuid())
                .fetch_one(setup.fixture.persistence.pool())
                .await
                .unwrap();
        assert!(!receipt.to_string().contains("execution-private-sentinel"));
        Box::pin(runtime.run(&setup.kind, &setup.claim))
            .await
            .completed_result()
            .unwrap();
        assert_eq!(
            transport.preparations.load(Ordering::SeqCst),
            1,
            "receipt replay never reads a credential"
        );
    }
}

#[tokio::test]
async fn vault_workflow_http_preparation_failure_leaves_intent_without_remote_effect() {
    let (setup, vault, _) = Box::pin(fixture("static-bearer")).await;
    let transport = ScriptedTransport::new(
        "execution-private-sentinel",
        "bearer",
        Delivery::PreparationUnavailable,
    );
    let failure =
        Box::pin(runtime(&setup, &vault, transport.clone()).run(&setup.kind, &setup.claim))
            .await
            .completed_result()
            .unwrap_err();
    assert_eq!(failure.failure.code().as_str(), "http.integration_retry");
    let counts = action_counts(&setup.fixture).await;
    assert_eq!(
        (counts.dispatches, counts.entries, counts.receipts),
        (0, 0, 0)
    );
    assert_eq!(transport.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn vault_workflow_http_uncertain_send_is_not_dispatched_twice() {
    let (setup, vault, _) = Box::pin(fixture("static-bearer")).await;
    let transport =
        ScriptedTransport::new("execution-private-sentinel", "bearer", Delivery::Uncertain);
    let runtime = runtime(&setup, &vault, transport.clone());
    for _ in 0..2 {
        assert!(
            Box::pin(runtime.run(&setup.kind, &setup.claim))
                .await
                .completed_result()
                .is_err()
        );
    }
    let counts = action_counts(&setup.fixture).await;
    assert_eq!(
        (counts.dispatches, counts.entries, counts.receipts),
        (1, 1, 0)
    );
    assert_eq!(transport.calls.load(Ordering::SeqCst), 1);
    assert_eq!(transport.preparations.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn vault_workflow_http_competing_claimants_have_one_business_entry() {
    let (setup, vault, _) = Box::pin(fixture("static-bearer")).await;
    let transport =
        ScriptedTransport::new("execution-private-sentinel", "bearer", Delivery::Accepted);
    let runtime = runtime(&setup, &vault, transport.clone());
    let (a, b) = tokio::join!(
        Box::pin(runtime.run(&setup.kind, &setup.claim)),
        Box::pin(runtime.run(&setup.kind, &setup.claim))
    );
    assert!(a.completed_result().is_ok() || b.completed_result().is_ok());
    assert_eq!(transport.calls.load(Ordering::SeqCst), 1);
    let counts = action_counts(&setup.fixture).await;
    assert_eq!(
        (counts.dispatches, counts.entries, counts.receipts),
        (1, 1, 1)
    );
}

#[tokio::test]
async fn vault_workflow_http_ownership_lost_during_preparation_sends_nothing() {
    let (setup, vault, _) = Box::pin(fixture("static-bearer")).await;
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let transport = ScriptedTransport::new(
        "execution-private-sentinel",
        "bearer",
        Delivery::Wait {
            started: started.clone(),
            release: release.clone(),
        },
    );
    let runtime = runtime(&setup, &vault, transport.clone());
    let (result, ()) = tokio::join!(Box::pin(runtime.run(&setup.kind, &setup.claim)), async {
        started.notified().await;
        sqlx::query("UPDATE background_tasks SET worker_id=$2 WHERE id=$1")
            .bind(setup.claim.fence.scope.job.0)
            .bind(Uuid::new_v4())
            .execute(setup.fixture.persistence.pool())
            .await
            .unwrap();
        release.notify_one();
    });
    assert!(result.completed_result().is_err());
    assert_eq!(transport.calls.load(Ordering::SeqCst), 0);
    assert_eq!(transport.closes.load(Ordering::SeqCst), 1);
    let counts = action_counts(&setup.fixture).await;
    assert_eq!(
        (counts.dispatches, counts.entries, counts.receipts),
        (0, 0, 0)
    );
}

#[tokio::test]
async fn sandbox_clone_stubs_installed_integration_http_uses_local_fixture_in_clone_and_attempt() {
    Box::pin(verify_installed_integration_http()).await;
}

async fn verify_installed_integration_http() {
    use crate::application::use_cases::agent::SpamScanning;
    use crate::{
        adapters::persistence::{
            blueprint_apply::{PostgresBlueprintApply, sandbox_setup::PostgresSandboxSetup},
            department::tests::blueprint_carried::indented,
            test_support::{insert_root_member, provisioning_templates},
        },
        application::{
            blueprint::{BlueprintUseCases, Encoding},
            ports::sandbox_setup::{
                CloneCompanySetup, FreezeSandboxSetup, InstantiateAttemptSetup, SandboxSetup,
            },
            workflow::{
                actions::SandboxEffectKind,
                activation::{ActivationRequest, WorkflowJobId},
                sandbox_control::{
                    EvalAttemptControl, SandboxController, SandboxEffectFixture,
                    SandboxFixtureScope, SandboxFixtureStore, SandboxScheduleFire,
                },
            },
        },
        entities::{
            access_level::AccessLevel, company_member::CompanyAccessRole, department::DepartmentId,
        },
        infra::workflow::WorkflowEngine,
    };

    let (source, vault, _) = Box::pin(fixture("static-bearer")).await;
    let transport =
        ScriptedTransport::new("execution-private-sentinel", "bearer", Delivery::Accepted);
    let adapter = runtime(&source, &vault, transport.clone());
    assert!(
        adapter
            .run(&source.kind, &source.claim)
            .await
            .completed_result()
            .is_ok()
    );
    assert_eq!(transport.preparations.load(Ordering::SeqCst), 1);
    assert_eq!(transport.calls.load(Ordering::SeqCst), 1);
    let p = &source.fixture.persistence;
    let actor = source.fixture.target.actor;
    let company = source.fixture.target.company;
    let root = DepartmentId::new(p.test_root_unit(company.as_uuid()).await);
    let slug: String =
        sqlx::query_scalar("SELECT slug::text FROM departments WHERE company_id=$1 AND id=$2")
            .bind(company.as_uuid())
            .bind(root.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    let user = Uuid::new_v4();
    let label = format!("http-seat-{}", user.simple());
    sqlx::query("INSERT INTO users (id,username,email,email_verified_at) VALUES($1,$2,$3,now())")
        .bind(user)
        .bind(&label)
        .bind(format!("{label}@example.test"))
        .execute(p.pool())
        .await
        .unwrap();
    let admin = insert_root_member(
        p.pool(),
        company,
        user,
        CompanyAccessRole::Admin,
        AccessLevel::MAX,
    )
    .await;
    let seat: String = sqlx::query_scalar(
        "SELECT slug::text FROM addresses WHERE company_id=$1 AND principal_id=$2 AND is_primary",
    )
    .bind(company.as_uuid())
    .bind(admin.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let workflow = Uuid::new_v4();
    let mut definition: Value = serde_json::from_str(
        &crate::application::workflow::registry::example("http.request")
            .unwrap()
            .source,
    )
    .unwrap();
    definition["workflow_id"] = json!(workflow);
    let body = indented(&serde_json::to_string_pretty(&definition).unwrap(), 8);
    let connection = source.connection.slug.as_str();
    let yaml = format!(
        "format_version: 1\nunit:\n  slug: {slug}\n  procedures:\n    - id: {workflow}\n      title: Use integration\n      source: |\n{body}      operations:\n        - slot: service\n          http: {{connection: {connection}, operation: http.request}}\n  desks:\n    - slug: setup-integrated-http\n      name: HTTP fixture\n      access: public\n      bindings:\n        - procedure: {{id: {workflow}}}\n          run_as: {seat}\n          resources: {{service: {{http: {connection}}}}}\n          schedules: [{{name: run-sandbox-http, every: 3600, timezone: UTC}}]\n"
    );
    let templates = provisioning_templates();
    let apply = PostgresBlueprintApply::new(p.clone(), templates.clone());
    let blueprints = BlueprintUseCases::new(
        Arc::new(p.clone()),
        Arc::new(p.clone()),
        Arc::new(apply.clone()),
        SpamScanning::Available,
        templates.blueprint(),
    );
    let preview = blueprints
        .preview(
            actor.user_id(),
            company.as_uuid(),
            root,
            yaml.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert!(preview.refusals.is_empty(), "{:?}", preview.refusals);
    blueprints
        .apply(
            actor.user_id(),
            company.as_uuid(),
            root,
            yaml.as_bytes(),
            Encoding::Yaml,
            preview.plan_digest.unwrap(),
            "integration-source-schedule".to_owned(),
        )
        .await
        .unwrap()
        .unwrap();
    let setup = PostgresSandboxSetup::new(apply, SpamScanning::Available);
    let clone = setup
        .clone_setup(CloneCompanySetup {
            source: company,
            root,
            actor,
            key: IdempotencyKey::parse("integration-clone").unwrap(),
            label: "Integration clone".into(),
            ttl: ChronoDuration::minutes(10),
            knowledge: Vec::new(),
        })
        .await
        .unwrap();
    let digest = setup
        .freeze(FreezeSandboxSetup {
            source: company,
            sandbox: clone.company,
            actor,
        })
        .await
        .unwrap();
    let eval = Uuid::new_v4();
    let attempt = setup
        .instantiate(InstantiateAttemptSetup {
            source: company,
            actor,
            eval_run: eval,
            snapshot_digest: digest,
            label: "Integration attempt".into(),
            ttl: ChronoDuration::minutes(10),
        })
        .await
        .unwrap();
    let engine =
        WorkflowEngine::for_tests_with_integrations(p.clone(), gateway(&vault, transport.clone()));
    let services = engine.services();
    let kind = WorkflowStepKind("http.request".into());
    let expected = json!({"status":200,"headers":{},"body":{"local":true}});
    for (tenant, eval) in [(clone.company, None), (attempt.company, Some(eval))] {
        let local: (Uuid, bool) = sqlx::query_as(
            "SELECT stub.connection_id,connection.sandbox_integration_stub AND NOT connection.bearer
                 AND num_nonnulls(connection.integration_account_id,connection.integration_grant_id,
                     connection.integration_authorization,connection.integration_grant_revision)=0
             FROM sandbox_connection_stubs AS stub JOIN workflow_http_connections AS connection
             ON (connection.company_id,connection.id)=(stub.company_id,stub.connection_id)
             WHERE stub.company_id=$1 AND stub.kind='http' AND stub.source_connection_id=$2",
        ).bind(tenant.as_uuid()).bind(source.connection.id).fetch_one(p.pool()).await.unwrap();
        assert_ne!(local.0, source.connection.id);
        assert!(local.1);
        let schedule: Uuid = sqlx::query_scalar(
            "SELECT id FROM channel_schedules WHERE company_id=$1 AND name='run-sandbox-http'",
        )
        .bind(tenant.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
        let capability = eval.map(|eval| EvalAttemptControl::for_fixture(tenant, eval));
        let controller = || match &capability {
            Some(capability) => SandboxController::Attempt(capability),
            None => SandboxController::Operator(actor),
        };
        for (key, attachment, outcome) in [
            ("without-fixture", None, "sandbox_no_fixture"),
            (
                "wrong-fixture",
                Some(SandboxEffectKind::Http),
                "sandbox_no_fixture",
            ),
            (
                "integration-fixture",
                Some(SandboxEffectKind::Integration),
                "fixture",
            ),
        ] {
            let occurrence = services
                .fire_sandbox_schedule(
                    controller(),
                    &SandboxScheduleFire {
                        company: tenant,
                        schedule,
                        key: IdempotencyKey::parse(key).unwrap(),
                    },
                )
                .await
                .unwrap();
            let (run, execution, job): (Uuid, Uuid, Uuid) = sqlx::query_as(
                "SELECT seed.run_id,execution.id,job.id FROM schedule_runs AS seed
                 JOIN workflow_executions AS execution ON (execution.company_id,execution.run_id)=(seed.company_id,seed.run_id)
                 JOIN background_tasks AS job ON (job.company_id,job.workflow_execution_id)=(execution.company_id,execution.id)
                 WHERE seed.company_id=$1 AND seed.id=$2",
            ).bind(tenant.as_uuid()).bind(occurrence).fetch_one(p.pool()).await.unwrap();
            let run = RunId::new(run);
            let execution = ExecutionId::new(execution);
            let claim = p
                .claim_io(
                    ActivationRequest {
                        company: tenant,
                        run,
                        execution,
                        job: WorkflowJobId(job),
                    },
                    WorkflowWorkerId(Uuid::new_v4()),
                    lease(),
                )
                .await
                .unwrap()
                .unwrap();
            let request = p.http_step_request(&claim, &kind).await.unwrap();
            assert!(request.context.sandbox_integration && request.context.integration.is_none());
            let intent = ActionService::new(p.clone())
                .prepare_step(request)
                .await
                .unwrap();
            if let Some(attachment) = attachment {
                p.attach_effect_fixture(
                    controller(),
                    SandboxEffectFixture {
                        scope: SandboxFixtureScope {
                            company: tenant,
                            run,
                            execution,
                            level: AccessLevel::PUBLIC,
                        },
                        kind: attachment,
                        operation: TypeName::parse("http.request").unwrap(),
                        logical_key: IdempotencyKey::parse(intent.invocation.as_uuid().to_string())
                            .unwrap(),
                        argument_digest: intent.approval_subject().argument_digest,
                        result: expected.clone(),
                    },
                )
                .await
                .unwrap();
            }
            for _ in 0..2 {
                let result = adapter.run(&kind, &claim).await.completed_result();
                if outcome == "fixture" {
                    assert_eq!(result.unwrap(), expected);
                } else {
                    assert_eq!(result.unwrap_err().failure.code().as_str(), outcome);
                }
            }
            let captured: Vec<String> = sqlx::query_scalar(
                "SELECT payload->>'outcome' FROM sandbox_intercepted_effects WHERE company_id=$1 AND source_execution_id=$2 AND kind='integration'",
            ).bind(tenant.as_uuid()).bind(execution.as_uuid()).fetch_all(p.pool()).await.unwrap();
            assert_eq!(captured, [outcome]);
            p.release_io(claim.fence, lease(), LeaseReleaseCause::LocalInterruption)
                .await
                .unwrap();
        }
    }
    // The production control above used the only provider preparation and call.
    assert_eq!(transport.preparations.load(Ordering::SeqCst), 1);
    assert_eq!(transport.calls.load(Ordering::SeqCst), 1);
}
