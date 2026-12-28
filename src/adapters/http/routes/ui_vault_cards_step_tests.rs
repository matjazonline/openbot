//! End-to-end database-backed tests for `integration.request_connect` (AC5) and
//! `integration.request_secret` (AC6) workflow steps through `WorkflowWorker`, in-app structured
//! `messages.interactive_prompt` rendering, verified exclusive Slack/Teams DM deliveries,
//! recipient-only authority, tamper refusal, wait expiry, and `in_app_only` suppression.

use super::*;
use crate::{
    adapters::{
        integrations::oauth_state::SignedConnectState,
        persistence::integration_connect_authority::PostgresConnectAuthority,
        protocols::{slack::SlackRenderer, teams::TeamsRenderer},
    },
    application::{
        ports::thread::ThreadPersistence,
        workflow::{
            decisions::DecisionNotices,
            lease::{LeasePolicy, WorkflowWorkerId},
            polling::PollPolicy,
            worker::{WorkflowHandler, WorkflowWorker},
        },
    },
    domain::entities::{
        access_level::AccessLevel,
        address::AddressTarget,
        transport::{ExternalConversationKind, TransportKind},
    },
    use_cases::thread::project_message,
};
use sha2::Digest;
use std::time::Duration;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

struct NoopHandler;

#[async_trait::async_trait]
impl WorkflowHandler for NoopHandler {
    fn supports(&self, _: &crate::application::workflow::polling::WorkflowStepKind) -> bool {
        false
    }
    async fn execute(
        &self,
        _: &crate::application::workflow::polling::WorkflowStepKind,
        _: &crate::application::workflow::lease::ClaimedWorkflow,
    ) -> crate::application::workflow::lease::WorkflowHandlerOutcome {
        unreachable!("card step tests use no I/O handlers")
    }
}

async fn drive_worker_until_idle(
    persistence: &PostgresPersistence,
    notices: &DecisionNotices,
    company_id: Uuid,
    run_id: Uuid,
) {
    use crate::application::workflow::polling::{PollCandidate, PollWork};

    let worker = WorkflowWorker {
        port: persistence,
        handler: &NoopHandler,
        notices: Some(notices),
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: LeasePolicy::new(Duration::from_secs(30)).unwrap(),
        poll: PollPolicy::new(Duration::from_secs(1), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    let shutdown = CancellationToken::new();
    for _ in 0..8 {
        let pending: Vec<(Uuid, Uuid)> = sqlx::query_as(
            "SELECT exec.id, job.id \
               FROM workflow_executions AS exec \
               JOIN background_tasks AS job \
                 ON job.company_id = exec.company_id \
                AND job.workflow_execution_id = exec.id \
              WHERE exec.company_id = $1 \
                AND exec.run_id = $2 \
                AND job.status = 'pending' \
              ORDER BY exec.created_at ASC",
        )
        .bind(company_id)
        .bind(run_id)
        .fetch_all(persistence.pool())
        .await
        .unwrap();
        if pending.is_empty() {
            break;
        }
        for (execution_id, job_id) in pending {
            let candidate = PollCandidate {
                scope: ActivationRequest {
                    company: CompanyId::new(company_id),
                    run: RunId::new(run_id),
                    execution: ExecutionId::new(execution_id),
                    job: WorkflowJobId(job_id),
                },
                work: PollWork::Job,
            };
            worker.process(candidate, &shutdown).await.unwrap();
        }
    }
}

fn build_chat_card_env(
    persistence: &Arc<PostgresPersistence>,
    config: &AppConfig,
    delivery_wakeups: Arc<Notify>,
) -> (CardTestEnv, DecisionNotices) {
    let cfg = AppConfig {
        app_domain_name: "app.openbots.example".into(),
        secure_cookies: true,
        jwt_secret: config.jwt_secret.clone(),
        ..AppConfig::for_test()
    };
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(Arc::new(
                SlackRenderer::new().with_public_origin(cfg.public_base_url()),
            ))
            .unwrap()
            .register(Arc::new(
                TeamsRenderer::new().with_public_origin(cfg.public_base_url()),
            ))
            .unwrap(),
    );
    let p = PostgresPersistence::with_credential_cipher(
        persistence.pool().clone(),
        CredentialCipher::for_test(),
    );
    let persistence = Arc::new(p.clone());
    let composer = DeliveryComposer::new(renderers, persistence.clone());
    let notices = DecisionNotices::new(
        composer.clone(),
        &cfg.public_base_url(),
        &cfg.app_domain_name,
    )
    .with_delivery_wakeups(delivery_wakeups.clone());

    let http = HttpDestinationPolicy::default();
    let registry = Arc::new(static_registry());
    let vault = PostgresVault::with_registry(p.clone(), registry.clone());
    let integration_bindings: Arc<dyn IntegrationBindings> =
        Arc::new(PostgresIntegrationBindings {
            persistence: p.clone(),
            vault: vault.clone(),
        });
    let connect = Arc::new(ConnectService {
        registry: registry.clone(),
        store: Arc::new(vault.clone()),
        codec: Arc::new(SignedConnectState::new(&cfg.jwt_secret)),
        authority: Arc::new(PostgresConnectAuthority {
            persistence: p.clone(),
        }),
    });
    let mcp_client: Arc<dyn crate::services::mcp_client::McpClient> =
        Arc::new(crate::adapters::mcp::HttpMcpClient::new(
            crate::adapters::mcp::policy::EndpointPolicy::default(),
        ));
    let execution = Arc::new(
        crate::application::integrations::execute::AuthenticatedExecution {
            registry,
            credentials: Arc::new(vault.clone()),
            transports: Arc::new(
                crate::adapters::integrations::execution::IntegrationTransports {
                    http: http.clone(),
                    mcp: mcp_client.clone(),
                },
            ),
        },
    );
    let integrations = vault.gateway(
        Arc::new(PostgresIntegrationBindings {
            persistence: p.clone(),
            vault: vault.clone(),
        }),
        connect,
        execution,
    );
    let knowledge = Arc::new(KnowledgeLibrary::new(
        persistence.clone(),
        Arc::new(DummyEmbedder),
    ));
    let engine = WorkflowEngine::new(
        p,
        WorkflowEngineSetup {
            meeting_storage: None,
            integrations: integrations.clone(),
            config: &cfg,
            composer,
            mcp_client,
            monitoring: Arc::new(crate::adapters::monitoring::InMemoryMonitor::new()),
            slots: 1,
            knowledge,
            http_destinations: http,
            delivery_wakeups: Some(delivery_wakeups),
            card_app_catalog: None,
        },
    )
    .expect("workflow engine");

    (
        CardTestEnv {
            persistence: persistence.clone(),
            workflow: engine.services(),
            integrations,
            integration_bindings,
        },
        notices,
    )
}

struct ExclusiveDmSeed<'a> {
    company_id: Uuid,
    channel_id: Uuid,
    owner_user_id: Uuid,
    recipient_principal_id: Uuid,
    transport: TransportKind,
    namespace: &'a str,
    endpoint_key: &'a str,
    extra_inbound_principal: Option<Uuid>,
}

async fn seed_verified_exclusive_dm(
    persistence: &PostgresPersistence,
    seed: ExclusiveDmSeed<'_>,
) -> Uuid {
    use crate::domain::entities::{creation::CreationProvenance, transport::ExternalTenantKey};
    use crate::use_cases::integration::{InstallationPersistence, InstallationWrite};

    let ExclusiveDmSeed {
        company_id,
        channel_id,
        owner_user_id,
        recipient_principal_id,
        transport,
        namespace,
        endpoint_key,
        extra_inbound_principal,
    } = seed;

    let pool = persistence.pool();
    let inst = InstallationPersistence::install(
        persistence,
        InstallationWrite {
            company_id,
            transport,
            external_tenant_key: ExternalTenantKey::parse(namespace).unwrap(),
            display_name: format!("Test Install {namespace}"),
            granted_scopes: vec!["chat:write".into()],
            metadata: json!({}),
            actor: CreationProvenance::user(owner_user_id),
        },
    )
    .await
    .unwrap();
    let binding_id = Uuid::new_v4();

    sqlx::query(
        "INSERT INTO participant_identities \
            (id, company_id, principal_id, transport, namespace, subject, status, claim_metadata, provenance) \
         VALUES ($1, $2, $3, $4, $5, $6, 'verified', '{\"version\":1,\"kind\":\"account\"}'::jsonb, 'account') \
         ON CONFLICT DO NOTHING",
    )
    .bind(Uuid::new_v4())
    .bind(company_id)
    .bind(recipient_principal_id)
    .bind(transport.as_str())
    .bind(namespace)
    .bind(format!("user-{}", recipient_principal_id.simple()))
    .execute(pool)
    .await
    .unwrap();

    let created_by = serde_json::to_value(CreationProvenance::user(owner_user_id)).unwrap();
    sqlx::query(
        "INSERT INTO channel_bindings \
            (id, company_id, channel_id, installation_id, transport, namespace, \
             external_endpoint_key, display_label, access_policy, delivery_policy, \
             status, created_by, access_snapshot, granted_by_user_id, granted_at, \
             external_conversation_kind, observed_member_count, metadata) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'DM Binding', 'target_acl', 'reply_and_initiate', \
                 'active', $8, '{\"version\":1,\"kind\":\"provider_conversation\"}'::jsonb, \
                 $9, CURRENT_TIMESTAMP, $10, 2, '{}'::jsonb)",
    )
    .bind(binding_id)
    .bind(company_id)
    .bind(channel_id)
    .bind(inst.id.as_uuid())
    .bind(transport.as_str())
    .bind(namespace)
    .bind(endpoint_key)
    .bind(created_by)
    .bind(owner_user_id)
    .bind(ExternalConversationKind::DirectMessage.as_str())
    .execute(pool)
    .await
    .unwrap();

    let thread_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO threads (id, company_id, channel_id, subject) VALUES ($1, $2, $3, 'DM')",
    )
    .bind(thread_id)
    .bind(company_id)
    .bind(channel_id)
    .execute(pool)
    .await
    .unwrap();

    for (idx, author_principal) in std::iter::once(recipient_principal_id)
        .chain(extra_inbound_principal)
        .enumerate()
    {
        let msg_id = Uuid::new_v4();
        let hash = sha2::Sha256::digest(format!("dm-{idx}-{binding_id}").as_bytes()).to_vec();
        sqlx::query(
            "INSERT INTO messages \
                (id, company_id, author_principal_id, subject, clean_text_body, \
                 direction, role, correlation_id, content_hash, audience, access_level, content_exact) \
             VALUES ($1, $2, $3, 'DM', 'hi', 'inbound', 'human', $4, $5, 'external_conversation', 0, NULL)",
        )
        .bind(msg_id)
        .bind(company_id)
        .bind(author_principal)
        .bind(Uuid::new_v4())
        .bind(hash)
        .execute(pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO external_messages \
                (id, company_id, binding_id, message_id, external_message_key) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(Uuid::new_v4())
        .bind(company_id)
        .bind(binding_id)
        .bind(msg_id)
        .bind(format!("ext-msg-{idx}-{}", Uuid::new_v4().simple()))
        .execute(pool)
        .await
        .unwrap();
    }

    binding_id
}

async fn admit_card_workflow(
    env: &CardTestEnv,
    fixture: &Fixture,
    step_type: &str,
    step_with: Value,
    delivery_policy: DeliveryPolicy,
) -> Uuid {
    let cid = CompanyId::new(fixture.company.id);
    let actor = WorkflowActor::authenticated(fixture.owner.id).unwrap();
    let workflow_id = WorkflowId::new(Uuid::new_v4());
    let source = json!({
        "format_version": 1,
        "workflow_id": workflow_id.to_string(),
        "input_schema": true,
        "parameter_schema": true,
        "output_schema": true,
        "resources": [],
        "entry": "start",
        "steps": {
            "start": {
                "type": step_type,
                "with": step_with,
                "routes": { "success": "finish" }
            },
            "finish": {
                "type": "data.map",
                "with": {
                    "value": { "ref": "/steps/start/output" },
                    "output_schema": { "literal": true }
                },
                "routes": { "success": "$end" }
            }
        },
        "limits": { "max_steps": 100, "max_context_bytes": 65536 }
    });

    let target = DefinitionTarget {
        company: cid,
        actor,
        workflow: workflow_id,
    };
    let defs = env.workflow.definitions(vec![], vec![]);
    let saved = defs
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: format!("Card E2E {step_type}"),
                description: String::new(),
                source: source.to_string(),
            },
        })
        .await
        .expect("save card draft");
    let version = VersionId::new(Uuid::new_v4());
    defs.publish(PublishDraft {
        target,
        expected: saved.revision(),
        version,
        key: IdempotencyKey::parse(format!("pub-card-{}", Uuid::new_v4().simple())).unwrap(),
        practice_moves: Vec::new(),
    })
    .await
    .expect("publish card draft");

    let binding_target = BindingTarget {
        company: cid,
        actor,
        binding: WorkflowBindingId::new(Uuid::new_v4()),
    };
    let bindings = env.workflow.bindings();
    let state = bindings
        .configure(ConfigureBinding {
            target: binding_target,
            expected: None,
            association: RelatedAssociation::Company,
            version,
            params: json!({}),
            resources: Default::default(),
            run_as: None,
            message_trigger: None,
            escalation: None,
        })
        .await
        .expect("configure binding");
    bindings
        .activate(SetBindingActivity {
            target: binding_target,
            expected: state.revision,
        })
        .await
        .expect("activate binding");

    let admitted = env
        .workflow
        .service()
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: cid,
            actor,
            binding_id: binding_target.binding,
            idempotency_key: IdempotencyKey::parse(format!("run-{}", Uuid::new_v4().simple()))
                .unwrap(),
            trigger: TriggerRef::new(cid, TriggerId::new(Uuid::new_v4()), TriggerSource::Manual)
                .unwrap(),
            input: json!({}),
            association: RelatedAssociation::Company,
            correlation_id: CorrelationId::new(),
            rerun_of: None,
            delivery_policy,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .expect("admit card workflow");
    match admitted {
        crate::application::workflow::AdmissionResult::Created(run) => run.as_uuid(),
        other => panic!("expected Created run, got {other:?}"),
    }
}

#[tokio::test]
async fn ac5_integration_request_connect_e2e_in_app_slack_dm_recipient_only_tamper_refusal_and_single_resume()
 {
    let _owned = own_database().await;
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let delivery_wakeups = Arc::new(Notify::new());
    let (env, notices) = build_chat_card_env(
        &fixture.persistence,
        &fixture.config,
        delivery_wakeups.clone(),
    );
    let pool = env.persistence.pool();

    let member_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(fixture.company.id)
    .bind(fixture.member.id)
    .fetch_one(pool)
    .await
    .unwrap();
    let owner_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(fixture.company.id)
    .bind(fixture.owner.id)
    .fetch_one(pool)
    .await
    .unwrap();

    // Seed one exclusive Slack DM for member AND one non-exclusive DM shared with owner.
    let excl_ns = format!("T_AC5_EXCL_{}", Uuid::new_v4().simple());
    let shared_ns = format!("T_AC5_SHRD_{}", Uuid::new_v4().simple());
    let exclusive_slack_binding = seed_verified_exclusive_dm(
        env.persistence.as_ref(),
        ExclusiveDmSeed {
            company_id: fixture.company.id,
            channel_id: fixture.channel,
            owner_user_id: fixture.owner.id,
            recipient_principal_id: member_principal,
            transport: TransportKind::Slack,
            namespace: &excl_ns,
            endpoint_key: "D_MEMBER_ONLY",
            extra_inbound_principal: None,
        },
    )
    .await;
    let shared_slack_binding = seed_verified_exclusive_dm(
        env.persistence.as_ref(),
        ExclusiveDmSeed {
            company_id: fixture.company.id,
            channel_id: fixture.channel,
            owner_user_id: fixture.owner.id,
            recipient_principal_id: member_principal,
            transport: TransportKind::Slack,
            namespace: &shared_ns,
            endpoint_key: "D_SHARED_BAD",
            extra_inbound_principal: Some(owner_principal),
        },
    )
    .await;

    // A connect card installs a manager's company binding proposal (fix-review D3.2).
    let connection = env
        .workflow
        .http_connections()
        .create_http(
            CompanyId::new(fixture.company.id),
            WorkflowActor::authenticated(fixture.owner.id).unwrap(),
            None,
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("acme-connect").unwrap(),
                origin: HttpOrigin::parse("https://api.acme-connect.example").unwrap(),
                bearer: false,
            },
        )
        .await
        .expect("create http connection");
    let proposal = env
        .integration_bindings
        .propose(
            fixture.owner.id,
            ProposeBinding {
                company: fixture.company.id,
                connection: connection.id,
                kind: BindingKind::Http,
                app: AppId::parse("static-bearer").unwrap(),
                expected_revision: connection.revision,
            },
        )
        .await
        .expect("propose binding");
    let proposal_id = Some(proposal.id);

    let run_id = admit_card_workflow(
        &env,
        &fixture,
        "integration.request_connect",
        json!({
            "app": { "literal": "static-bearer" },
            "destination": { "literal": "https://api.acme-connect.example" },
            "recipient_user_id": { "literal": fixture.member.id.to_string() },
            "proposal_id": { "literal": proposal.id.to_string() },
            "scopes": { "literal": ["read:items"] }
        }),
        DeliveryPolicy::Deliver,
    )
    .await;

    // Drive worker and verify run state + hoisted delivery_wakeups notification.
    drive_worker_until_idle(&env.persistence, &notices, fixture.company.id, run_id).await;
    let run_state_after_park: (String, Option<String>) = sqlx::query_as(
        "SELECT state, waiting_reason FROM workflow_runs WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.company.id)
    .bind(run_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        run_state_after_park,
        ("waiting".to_string(), Some("event".to_string()))
    );
    tokio::time::timeout(Duration::from_secs(1), delivery_wakeups.notified())
        .await
        .expect("hoisted delivery_wakeups must be notified after parking external DM card");

    // 1. Verify wait & pinned card binding row.
    let (wait_state, correlation, message_id): (String, String, Uuid) = sqlx::query_as(
        "SELECT w.state, c.correlation, c.message_id \
           FROM workflow_integration_card_waits AS c \
           JOIN workflow_waits AS w \
             ON (w.company_id, w.run_id, w.execution_id, w.id) = (c.company_id, c.run_id, c.execution_id, c.wait_id) \
          WHERE c.company_id = $1 AND c.run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(run_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(wait_state, "waiting");
    assert!(correlation.starts_with("connect-card:"));

    // 2. Verify in-app message lives on member's direct thread and renders ONLY from interactive_prompt.
    let (thread_id, thread_principal): (Uuid, Option<Uuid>) = sqlx::query_as(
        "SELECT t.id, t.principal_id \
           FROM thread_messages AS tm \
           JOIN threads AS t ON t.company_id = tm.company_id AND t.id = tm.thread_id \
          WHERE tm.company_id = $1 AND tm.message_id = $2",
    )
    .bind(fixture.company.id)
    .bind(message_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(thread_principal, Some(member_principal));

    let views = env
        .persistence
        .list_thread_message_views(thread_id)
        .await
        .unwrap();
    let card_view = views
        .iter()
        .find(|v| v.canonical_id.as_uuid() == message_id)
        .expect("card message in direct thread");
    assert!(card_view.interactive_prompt.is_some());
    let rendered = crate::adapters::http::pages::message_bubble_chat(
        card_view,
        None,
        crate::adapters::http::pages::MessageScope {
            company_id: fixture.company.id,
            target: AddressTarget::Principal(crate::entities::transport::PrincipalId::new(
                member_principal,
            )),
        },
        crate::adapters::http::pages::RunLinkAccess::Label,
    );
    assert!(rendered.contains(r#"data-prompt-kind="connect_app_card""#));
    assert!(rendered.contains("/ui/profile/vault/connect?"));

    // Restricting the message clears `interactive_prompt`.
    let mut restricted_view = card_view.clone();
    restricted_view.access_level = AccessLevel::try_from(5).unwrap();
    project_message(&mut restricted_view, AccessLevel::PUBLIC);
    assert!(restricted_view.restricted);
    assert!(restricted_view.interactive_prompt.is_none());

    // 3. Verify Slack DM delivery enqueued ONLY on the exclusive DM binding with APP_DOMAIN_NAME prefix.
    let deliveries: Vec<(Uuid, serde_json::Value)> = sqlx::query_as(
        "SELECT d.destination_binding_id, p.payload \
           FROM message_deliveries AS d \
           JOIN message_delivery_parts AS p \
             ON p.company_id = d.company_id AND p.delivery_id = d.id AND p.part_index = 0 \
          WHERE d.company_id = $1 AND d.idempotency_key LIKE 'notification:integration-card:%'",
    )
    .bind(fixture.company.id)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].0, exclusive_slack_binding);
    assert_ne!(deliveries[0].0, shared_slack_binding);
    let slack_payload = deliveries[0].1.to_string();
    assert!(
        slack_payload.contains("https://app.openbots.example/ui/profile/vault/connect?"),
        "Slack Block Kit link must be prefixed with APP_DOMAIN_NAME: {slack_payload}"
    );

    // 4. Create a ready personal vault account for recipient (member) AND for owner.
    let member_account = env
        .integrations
        .create_static_account(
            &verified_owner(&AuthenticatedUser {
                id: fixture.member.id,
            }),
            StaticAccountInput {
                key: AccountKey::parse("member-acme").unwrap(),
                app: AppId::parse("static-bearer").unwrap(),
                metadata: AccountMetadata::new("Member Acme".to_string(), None).unwrap(),
                value: SecretString::from("member-token".to_string()),
            },
        )
        .await
        .unwrap();
    let owner_account = env
        .integrations
        .create_static_account(
            &verified_owner(&AuthenticatedUser {
                id: fixture.owner.id,
            }),
            StaticAccountInput {
                key: AccountKey::parse("owner-acme").unwrap(),
                app: AppId::parse("static-bearer").unwrap(),
                metadata: AccountMetadata::new("Owner Acme".to_string(), None).unwrap(),
                value: SecretString::from("owner-token".to_string()),
            },
        )
        .await
        .unwrap();

    // 5. Non-recipient (even Company Owner!) is refused GET & POST with 403 Forbidden.
    assert!(matches!(
        connect_consent_page(
            env.workspace(&fixture, fixture.owner.id),
            Query(ConnectConsentQuery {
                company_id: fixture.company.id,
                app: "static-bearer".into(),
                destination: "https://api.acme-connect.example".into(),
                proposal_id,
                run_id: Some(run_id),
                correlation: Some(correlation.clone()),
            }),
        )
        .await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        confirm_connect_and_resume(
            env.workspace(&fixture, fixture.owner.id),
            HeaderMap::new(),
            Form(ConfirmConnectForm {
                card_session: None,
                screening_acceptance: None,
                company_id: fixture.company.id,
                app: "static-bearer".into(),
                destination: "https://api.acme-connect.example".into(),
                account_revision: format!(
                    "{}:{}",
                    owner_account.id.as_uuid(),
                    owner_account.authorization_revision.get()
                ),
                proposal_id,
                run_id: Some(run_id),
                correlation: Some(correlation.clone()),
            }),
        )
        .await,
        Err(AppError::Forbidden(_))
    ));

    // 6. Recipient with omitted/mismatched correlation or tampered destination/app/proposal is refused (403).
    for (bad_app, bad_dest, bad_prop, bad_corr) in [
        (
            "static-bearer",
            "https://api.acme-connect.example",
            proposal_id,
            None,
        ),
        (
            "static-bearer",
            "https://api.acme-connect.example",
            proposal_id,
            Some("wrong-correlation".to_string()),
        ),
        (
            "static-bearer",
            "https://evil.attacker.example",
            proposal_id,
            Some(correlation.clone()),
        ),
        (
            "static-api-key",
            "https://api.acme-connect.example",
            proposal_id,
            Some(correlation.clone()),
        ),
        (
            "static-bearer",
            "https://api.acme-connect.example",
            None,
            Some(correlation.clone()),
        ),
        (
            "static-bearer",
            "https://api.acme-connect.example",
            Some(Uuid::new_v4()),
            Some(correlation.clone()),
        ),
    ] {
        assert!(matches!(
            connect_consent_page(
                env.workspace(&fixture, fixture.member.id),
                Query(ConnectConsentQuery {
                    company_id: fixture.company.id,
                    app: bad_app.into(),
                    destination: bad_dest.into(),
                    proposal_id: bad_prop,
                    run_id: Some(run_id),
                    correlation: bad_corr,
                }),
            )
            .await,
            Err(AppError::Forbidden(_))
        ));
    }

    // 7. Recipient opens GET (200 OK) and confirms POST -> resumes parked workflow ONCE.
    let get_ok = connect_consent_page(
        env.workspace(&fixture, fixture.member.id),
        Query(ConnectConsentQuery {
            company_id: fixture.company.id,
            app: "static-bearer".into(),
            destination: "https://api.acme-connect.example".into(),
            proposal_id,
            run_id: Some(run_id),
            correlation: Some(correlation.clone()),
        }),
    )
    .await
    .expect("recipient GET connect card");
    assert_eq!(get_ok.status(), StatusCode::OK);

    // A submit that confirmed the proposal and then failed before recording the event (here:
    // the confirmation alone) is retried: the recipient's replay with the same account
    // re-confirms instead of failing on the consumed proposal (fix-review 3.1).
    let member_owner = verified_owner(&AuthenticatedUser {
        id: fixture.member.id,
    });
    env.integration_bindings
        .confirm(
            member_owner.clone(),
            proposal.id,
            member_account.id,
            member_account.authorization_revision,
        )
        .await
        .expect("first confirmation");
    for (who, account) in [
        (fixture.owner.id, owner_account.id),
        (fixture.member.id, owner_account.id),
    ] {
        assert!(
            env.integration_bindings
                .confirm(
                    verified_owner(&AuthenticatedUser { id: who }),
                    proposal.id,
                    account,
                    owner_account.authorization_revision,
                )
                .await
                .is_err(),
            "only the confirmer, with the same account, may replay the proposal"
        );
    }

    let confirm_1 = confirm_connect_and_resume(
        env.workspace(&fixture, fixture.member.id),
        HeaderMap::new(),
        Form(ConfirmConnectForm {
            card_session: None,
            screening_acceptance: None,
            company_id: fixture.company.id,
            app: "static-bearer".into(),
            destination: "https://api.acme-connect.example".into(),
            account_revision: format!(
                "{}:{}",
                member_account.id.as_uuid(),
                member_account.authorization_revision.get()
            ),
            proposal_id,
            run_id: Some(run_id),
            correlation: Some(correlation.clone()),
        }),
    )
    .await
    .expect("recipient first confirm");
    let (status_1, html_1) = response_text(confirm_1).await;
    assert_eq!(status_1, StatusCode::OK);
    assert!(html_1.contains("App access confirmed and parked workflow resumed."));

    // Drive successor step `finish` to completion and verify run output.
    drive_worker_until_idle(&env.persistence, &notices, fixture.company.id, run_id).await;
    let (run_state, run_output): (String, Option<Value>) = sqlx::query_as(
        "SELECT r.state, e.committed_output \
           FROM workflow_runs AS r \
           LEFT JOIN workflow_executions AS e \
             ON e.company_id = r.company_id AND e.run_id = r.id AND e.id = r.terminal_execution_id \
          WHERE r.company_id = $1 AND r.id = $2",
    )
    .bind(fixture.company.id)
    .bind(run_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(run_state, "succeeded");
    let (installed, consumed_by): (Option<Uuid>, Option<Uuid>) = sqlx::query_as(
        "SELECT connection.integration_account_id, proposal.confirmed_by \
           FROM workflow_http_connections AS connection \
           JOIN integration_binding_proposals AS proposal ON proposal.connection_id = connection.id \
          WHERE connection.company_id = $1 AND connection.id = $2 AND proposal.id = $3",
    )
    .bind(fixture.company.id)
    .bind(connection.id)
    .bind(proposal.id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(installed, Some(member_account.id.as_uuid()));
    assert_eq!(consumed_by, Some(fixture.member.id));
    assert_eq!(
        run_output,
        Some(json!({
            "status": "connected",
            "app": "static-bearer",
            "account_id": member_account.id.as_uuid().to_string(),
            "destination": "https://api.acme-connect.example"
        }))
    );

    // 8. Second confirm does NOT re-resume; post-completion GET renders cleanly for recipient
    //    and STILL refuses non-recipient (owner).
    let confirm_2 = confirm_connect_and_resume(
        env.workspace(&fixture, fixture.member.id),
        HeaderMap::new(),
        Form(ConfirmConnectForm {
            card_session: None,
            screening_acceptance: None,
            company_id: fixture.company.id,
            app: "static-bearer".into(),
            destination: "https://api.acme-connect.example".into(),
            account_revision: format!(
                "{}:{}",
                member_account.id.as_uuid(),
                member_account.authorization_revision.get()
            ),
            proposal_id,
            run_id: Some(run_id),
            correlation: Some(correlation.clone()),
        }),
    )
    .await
    .expect("recipient second confirm");
    let (status_2, html_2) = response_text(confirm_2).await;
    assert_eq!(status_2, StatusCode::OK);
    assert!(!html_2.contains("parked workflow resumed"));

    let post_get = connect_consent_page(
        env.workspace(&fixture, fixture.member.id),
        Query(ConnectConsentQuery {
            company_id: fixture.company.id,
            app: "static-bearer".into(),
            destination: "https://api.acme-connect.example".into(),
            proposal_id,
            run_id: Some(run_id),
            correlation: Some(correlation.clone()),
        }),
    )
    .await
    .expect("post-completion GET renders cleanly for recipient");
    let (post_status, post_html) = response_text(post_get).await;
    assert_eq!(post_status, StatusCode::OK);
    assert!(post_html.contains("already been completed"));

    assert!(matches!(
        connect_consent_page(
            env.workspace(&fixture, fixture.owner.id),
            Query(ConnectConsentQuery {
                company_id: fixture.company.id,
                app: "static-bearer".into(),
                destination: "https://api.acme-connect.example".into(),
                proposal_id,
                run_id: Some(run_id),
                correlation: Some(correlation),
            }),
        )
        .await,
        Err(AppError::Forbidden(_))
    ));
}

#[tokio::test]
async fn ac6_integration_request_secret_e2e_in_app_teams_dm_expiry_and_in_app_only() {
    let _owned = own_database().await;
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let delivery_wakeups = Arc::new(Notify::new());
    let (env, notices) = build_chat_card_env(
        &fixture.persistence,
        &fixture.config,
        delivery_wakeups.clone(),
    );
    let pool = env.persistence.pool();

    let member_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(fixture.company.id)
    .bind(fixture.member.id)
    .fetch_one(pool)
    .await
    .unwrap();

    // Seed verified exclusive Microsoft Teams DM for member.
    let teams_ns = format!("tenant-ac6-{}", Uuid::new_v4().simple());
    let teams_binding = seed_verified_exclusive_dm(
        env.persistence.as_ref(),
        ExclusiveDmSeed {
            company_id: fixture.company.id,
            channel_id: fixture.channel,
            owner_user_id: fixture.owner.id,
            recipient_principal_id: member_principal,
            transport: TransportKind::MicrosoftTeams,
            namespace: &teams_ns,
            endpoint_key: "19:member-personal-dm@unq.gbl.spaces",
            extra_inbound_principal: None,
        },
    )
    .await;

    // --- Sub-scenario A: Happy path + Teams Adaptive Card (zero Input.Text) + recipient-only + zero secret leak ---
    let run_id = admit_card_workflow(
        &env,
        &fixture,
        "integration.request_secret",
        json!({
            "app": { "literal": "static-api-key" },
            "secret_key": { "literal": "stripe-billing-key" },
            "credential_label": { "literal": "Stripe Billing API Key" },
            "destination": { "literal": "https://api.stripe.com" },
            "recipient_user_id": { "literal": fixture.member.id.to_string() }
        }),
        DeliveryPolicy::Deliver,
    )
    .await;

    drive_worker_until_idle(&env.persistence, &notices, fixture.company.id, run_id).await;

    let (correlation, message_id): (String, Uuid) = sqlx::query_as(
        "SELECT correlation, message_id \
           FROM workflow_integration_card_waits \
          WHERE company_id = $1 AND run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(run_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(correlation.starts_with("secret-card:"));

    // Verify in-app structured rendering.
    let thread_id: Uuid = sqlx::query_scalar(
        "SELECT thread_id FROM thread_messages WHERE company_id = $1 AND message_id = $2",
    )
    .bind(fixture.company.id)
    .bind(message_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let views = env
        .persistence
        .list_thread_message_views(thread_id)
        .await
        .unwrap();
    let card_view = views
        .iter()
        .find(|v| v.canonical_id.as_uuid() == message_id)
        .unwrap();
    let rendered = crate::adapters::http::pages::message_bubble_chat(
        card_view,
        None,
        crate::adapters::http::pages::MessageScope {
            company_id: fixture.company.id,
            target: AddressTarget::Principal(crate::entities::transport::PrincipalId::new(
                member_principal,
            )),
        },
        crate::adapters::http::pages::RunLinkAccess::Label,
    );
    assert!(rendered.contains(r#"data-prompt-kind="request_secret_card""#));
    assert!(rendered.contains("/ui/profile/vault/request-secret?"));

    // Verify Teams Adaptive Card delivery has Action.OpenUrl and ZERO Input.Text.
    let teams_parts: Vec<(Uuid, Value)> = sqlx::query_as(
        "SELECT d.destination_binding_id, p.payload \
           FROM message_deliveries AS d \
           JOIN message_delivery_parts AS p \
             ON p.company_id = d.company_id AND p.delivery_id = d.id AND p.part_index = 0 \
          WHERE d.company_id = $1 AND d.idempotency_key LIKE 'notification:integration-card:%'",
    )
    .bind(fixture.company.id)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(teams_parts.len(), 1);
    assert_eq!(teams_parts[0].0, teams_binding);
    let teams_json = teams_parts[0].1.to_string();
    assert!(teams_json.contains("Action.OpenUrl"), "{teams_json}");
    assert!(
        teams_json.contains("https://app.openbots.example/ui/profile/vault/request-secret?"),
        "{teams_json}"
    );
    assert!(
        !teams_json.contains("Input.Text"),
        "Teams RequestSecretCard must never embed Input.Text"
    );

    // Owner (non-recipient) & tampered secret_key are refused (403 Forbidden).
    assert!(matches!(
        request_secret_page(
            env.workspace(&fixture, fixture.owner.id),
            Query(RequestSecretQuery {
                company_id: fixture.company.id,
                key: "stripe-billing-key".into(),
                app: "static-api-key".into(),
                label: "Stripe Billing API Key".into(),
                destination: "https://api.stripe.com".into(),
                proposal_id: None,
                run_id: Some(run_id),
                correlation: Some(correlation.clone()),
            }),
        )
        .await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        request_secret_page(
            env.workspace(&fixture, fixture.member.id),
            Query(RequestSecretQuery {
                company_id: fixture.company.id,
                key: "tampered-key".into(),
                app: "static-api-key".into(),
                label: "Stripe Billing API Key".into(),
                destination: "https://api.stripe.com".into(),
                proposal_id: None,
                run_id: Some(run_id),
                correlation: Some(correlation.clone()),
            }),
        )
        .await,
        Err(AppError::Forbidden(_))
    ));

    // Recipient submits secret -> saved encrypted, never echoed in HTML or event payload, run completes.
    let secret_plaintext = "sk_live_ac6_never_leak_99887766";
    let submit_resp = submit_request_secret(
        env.workspace(&fixture, fixture.member.id),
        Form(RequestSecretForm {
            company_id: fixture.company.id,
            app: "static-api-key".into(),
            destination: "https://api.stripe.com".into(),
            key: "stripe-billing-key".into(),
            label: "Stripe Billing API Key".into(),
            value: SecretString::from(secret_plaintext.to_string()),
            proposal_id: None,
            run_id: Some(run_id),
            correlation: Some(correlation.clone()),
        }),
    )
    .await
    .expect("recipient submits secret");
    let (submit_status, submit_html) = response_text(submit_resp).await;
    assert_eq!(submit_status, StatusCode::OK);
    assert!(submit_html.contains("parked workflow resumed"));
    assert!(!submit_html.contains(secret_plaintext));

    drive_worker_until_idle(&env.persistence, &notices, fixture.company.id, run_id).await;
    let (run_state, run_output): (String, Option<Value>) = sqlx::query_as(
        "SELECT r.state, e.committed_output \
           FROM workflow_runs AS r \
           LEFT JOIN workflow_executions AS e \
             ON e.company_id = r.company_id AND e.run_id = r.id AND e.id = r.terminal_execution_id \
          WHERE r.company_id = $1 AND r.id = $2",
    )
    .bind(fixture.company.id)
    .bind(run_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(run_state, "succeeded");
    let output = run_output.expect("completed output");
    assert_eq!(output["status"], "saved");
    assert_eq!(output["key"], "stripe-billing-key");
    assert_eq!(output["app"], "static-api-key");
    assert_eq!(output["destination"], "https://api.stripe.com");
    assert!(!output.to_string().contains(secret_plaintext));

    // fix-review 3.1: a resubmit of the completed card (a double click, or the back button)
    // changes nothing: no second account, no replaced value, and the page says it is done.
    let stored_revision = || async {
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT count(*), coalesce(max(revision), 0) FROM integration_accounts WHERE key = 'stripe-billing-key' \
               AND owner_subject = $1",
        )
        .bind(fixture.member.id.to_string())
        .fetch_one(pool)
        .await
        .unwrap()
    };
    let before_resubmit = stored_revision().await;
    assert_eq!(before_resubmit.0, 1, "the first submit saved one account");
    let resubmit = submit_request_secret(
        env.workspace(&fixture, fixture.member.id),
        Form(RequestSecretForm {
            company_id: fixture.company.id,
            app: "static-api-key".into(),
            destination: "https://api.stripe.com".into(),
            key: "stripe-billing-key".into(),
            label: "Stripe Billing API Key".into(),
            value: SecretString::from("sk_live_ac6_second_value".to_string()),
            proposal_id: None,
            run_id: Some(run_id),
            correlation: Some(correlation.clone()),
        }),
    )
    .await
    .expect("a resubmit of a completed card renders its notice");
    let (resubmit_status, resubmit_html) = response_text(resubmit).await;
    assert_eq!(resubmit_status, StatusCode::OK);
    assert!(
        resubmit_html.contains("already been completed"),
        "{resubmit_html}"
    );
    assert_eq!(stored_revision().await, before_resubmit);

    // --- Sub-scenario B: Wait expiry via sweep_waits + post-expiry GET ---
    let expiring_run_id = admit_card_workflow(
        &env,
        &fixture,
        "integration.request_secret",
        json!({
            "app": { "literal": "static-api-key" },
            "secret_key": { "literal": "expiring-key" },
            "credential_label": { "literal": "Expiring Key" },
            "destination": { "literal": "https://api.stripe.com" },
            "recipient_user_id": { "literal": fixture.member.id.to_string() }
        }),
        DeliveryPolicy::Deliver,
    )
    .await;
    drive_worker_until_idle(
        &env.persistence,
        &notices,
        fixture.company.id,
        expiring_run_id,
    )
    .await;

    let expiring_corr: String = sqlx::query_scalar(
        "SELECT correlation FROM workflow_integration_card_waits WHERE company_id = $1 AND run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(expiring_run_id)
    .fetch_one(pool)
    .await
    .unwrap();

    // Backdate created_at & deadline so sweep_waits expires the wait cleanly (keeping deadline > created_at).
    sqlx::query(
        "UPDATE workflow_waits \
            SET created_at = clock_timestamp() - interval '10 seconds', \
                deadline = clock_timestamp() - interval '5 seconds' \
          WHERE company_id = $1 AND run_id = $2 AND state = 'waiting'",
    )
    .bind(fixture.company.id)
    .bind(expiring_run_id)
    .execute(pool)
    .await
    .unwrap();
    let swept = env.workflow.waits().sweep_waits(16).await.unwrap();
    assert!(swept >= 1);

    let (exp_wait_state, exp_run_state): (String, String) = sqlx::query_as(
        "SELECT w.state, r.state \
           FROM workflow_waits AS w \
           JOIN workflow_runs AS r ON r.company_id = w.company_id AND r.id = w.run_id \
          WHERE w.company_id = $1 AND w.run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(expiring_run_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(exp_wait_state, "expired");
    assert_eq!(exp_run_state, "failed");

    let expired_get = request_secret_page(
        env.workspace(&fixture, fixture.member.id),
        Query(RequestSecretQuery {
            company_id: fixture.company.id,
            key: "expiring-key".into(),
            app: "static-api-key".into(),
            label: "Expiring Key".into(),
            destination: "https://api.stripe.com".into(),
            proposal_id: None,
            run_id: Some(expiring_run_id),
            correlation: Some(expiring_corr.clone()),
        }),
    )
    .await
    .expect("post-expiry GET renders cleanly for recipient");
    let (exp_status, exp_html) = response_text(expired_get).await;
    assert_eq!(exp_status, StatusCode::OK);
    assert!(exp_html.contains("has expired"));

    // fix-review 3.1: submitting the expired card saves nothing.
    let expired_post = submit_request_secret(
        env.workspace(&fixture, fixture.member.id),
        Form(RequestSecretForm {
            company_id: fixture.company.id,
            app: "static-api-key".into(),
            destination: "https://api.stripe.com".into(),
            key: "expiring-key".into(),
            label: "Expiring Key".into(),
            value: SecretString::from("sk_live_expired_never_saved".to_string()),
            proposal_id: None,
            run_id: Some(expiring_run_id),
            correlation: Some(expiring_corr.clone()),
        }),
    )
    .await
    .expect("an expired card's submit renders its notice");
    let (expired_post_status, expired_post_html) = response_text(expired_post).await;
    assert_eq!(expired_post_status, StatusCode::OK);
    assert!(expired_post_html.contains("has expired"));
    let expired_saved: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM integration_accounts WHERE key = 'expiring-key' AND owner_subject = $1",
    )
    .bind(fixture.member.id.to_string())
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(expired_saved, 0, "an expired card stores no secret");

    assert!(matches!(
        request_secret_page(
            env.workspace(&fixture, fixture.owner.id),
            Query(RequestSecretQuery {
                company_id: fixture.company.id,
                key: "expiring-key".into(),
                app: "static-api-key".into(),
                label: "Expiring Key".into(),
                destination: "https://api.stripe.com".into(),
                proposal_id: None,
                run_id: Some(expiring_run_id),
                correlation: Some(expiring_corr),
            }),
        )
        .await,
        Err(AppError::Forbidden(_))
    ));

    // --- Sub-scenario C: delivery_policy = 'in_app_only' suppresses external Teams deliveries ---
    let deliveries_before: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM message_deliveries \
          WHERE company_id = $1 AND idempotency_key LIKE 'notification:integration-card:%'",
    )
    .bind(fixture.company.id)
    .fetch_one(pool)
    .await
    .unwrap();

    let in_app_run_id = admit_card_workflow(
        &env,
        &fixture,
        "integration.request_secret",
        json!({
            "app": { "literal": "static-api-key" },
            "secret_key": { "literal": "in-app-only-key" },
            "credential_label": { "literal": "In-App Only Key" },
            "destination": { "literal": "https://api.stripe.com" },
            "recipient_user_id": { "literal": fixture.member.id.to_string() }
        }),
        DeliveryPolicy::InAppOnly,
    )
    .await;

    drive_worker_until_idle(
        &env.persistence,
        &notices,
        fixture.company.id,
        in_app_run_id,
    )
    .await;

    let in_app_msg_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_integration_card_waits WHERE company_id = $1 AND run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(in_app_run_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        in_app_msg_count, 1,
        "in-app card wait must still be created"
    );

    let deliveries_after: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM message_deliveries \
          WHERE company_id = $1 AND idempotency_key LIKE 'notification:integration-card:%'",
    )
    .bind(fixture.company.id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        deliveries_after, deliveries_before,
        "in_app_only run must enqueue zero external Slack/Teams deliveries"
    );
}

/// fix-review 3.3: deleting a card's recipient fails the waiting step terminally in the same
/// transaction, through the production account-deletion port, instead of leaving a card nobody
/// may answer waiting until its deadline.
#[tokio::test]
async fn deleting_the_recipient_fails_the_waiting_card_step() {
    use crate::application::ports::account_deletion::HostAccountDeletion;

    let _owned = own_database().await;
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let (env, notices) = build_chat_card_env(
        &fixture.persistence,
        &fixture.config,
        Arc::new(Notify::new()),
    );
    let pool = env.persistence.pool();
    let run_id = admit_card_workflow(
        &env,
        &fixture,
        "integration.request_secret",
        json!({
            "app": { "literal": "static-api-key" },
            "secret_key": { "literal": "stripe-billing-key" },
            "credential_label": { "literal": "Stripe Billing API Key" },
            "destination": { "literal": "https://api.stripe.com" },
            "recipient_user_id": { "literal": fixture.member.id.to_string() }
        }),
        DeliveryPolicy::InAppOnly,
    )
    .await;
    drive_worker_until_idle(&env.persistence, &notices, fixture.company.id, run_id).await;
    let wait_id: Uuid = sqlx::query_scalar(
        "SELECT wait_id FROM workflow_integration_card_waits WHERE company_id = $1 AND run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(run_id)
    .fetch_one(pool)
    .await
    .unwrap();

    HostAccountDeletion::delete_user_account(env.persistence.as_ref(), fixture.member.id)
        .await
        .expect("delete the recipient's account");

    let (wait_state, failure_code): (String, Option<String>) = sqlx::query_as(
        "SELECT state, failure_code FROM workflow_waits WHERE company_id = $1 AND id = $2",
    )
    .bind(fixture.company.id)
    .bind(wait_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        (wait_state.as_str(), failure_code.as_deref()),
        ("failed", Some("recipient_gone"))
    );
    let run_state: String =
        sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id = $1 AND id = $2")
            .bind(fixture.company.id)
            .bind(run_id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(run_state, "failed");
    let pins: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_integration_card_waits WHERE company_id = $1 AND run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(run_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(pins, 0, "the pin goes with the recipient");
}

/// fix-review 3.8: two submits of one secret card race. Both requests succeed, the card's key
/// holds one account, the event is recorded once, and the run resumes once.
#[tokio::test]
async fn two_concurrent_submits_of_one_secret_card_resume_it_once() {
    let _owned = own_database().await;
    let Some(fixture) = Fixture::new().await else {
        return;
    };
    let (env, notices) = build_chat_card_env(
        &fixture.persistence,
        &fixture.config,
        Arc::new(Notify::new()),
    );
    let pool = env.persistence.pool();
    let run_id = admit_card_workflow(
        &env,
        &fixture,
        "integration.request_secret",
        json!({
            "app": { "literal": "static-api-key" },
            "secret_key": { "literal": "raced-key" },
            "credential_label": { "literal": "Raced key" },
            "destination": { "literal": "https://api.stripe.com" },
            "recipient_user_id": { "literal": fixture.member.id.to_string() }
        }),
        DeliveryPolicy::InAppOnly,
    )
    .await;
    drive_worker_until_idle(&env.persistence, &notices, fixture.company.id, run_id).await;
    let correlation: String = sqlx::query_scalar(
        "SELECT correlation FROM workflow_integration_card_waits WHERE company_id = $1 AND run_id = $2",
    )
    .bind(fixture.company.id)
    .bind(run_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let submit = |value: &str| {
        submit_request_secret(
            env.workspace(&fixture, fixture.member.id),
            Form(RequestSecretForm {
                company_id: fixture.company.id,
                app: "static-api-key".into(),
                destination: "https://api.stripe.com".into(),
                key: "raced-key".into(),
                label: "Raced key".into(),
                value: SecretString::from(value.to_string()),
                proposal_id: None,
                run_id: Some(run_id),
                correlation: Some(correlation.clone()),
            }),
        )
    };
    let (first, second) = tokio::join!(submit("first-value"), submit("second-value"));
    for response in [first, second] {
        let (status, html) = response_text(response.expect("each submit succeeds")).await;
        assert_eq!(status, StatusCode::OK, "{html}");
    }

    let accounts: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM integration_accounts WHERE owner_subject = $1 AND key = 'raced-key'",
    )
    .bind(fixture.member.id.to_string())
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(accounts, 1, "the key holds one account");
    let events: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_wait_events WHERE company_id = $1 AND run_id = $2 AND correlation = $3",
    )
    .bind(fixture.company.id)
    .bind(run_id)
    .bind(&correlation)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(events, 1, "the card's event is recorded once");

    drive_worker_until_idle(&env.persistence, &notices, fixture.company.id, run_id).await;
    let (run_state, finishes): (String, i64) = sqlx::query_as(
        "SELECT run.state, (SELECT count(*) FROM workflow_executions AS execution \
                             WHERE execution.company_id = run.company_id \
                               AND execution.run_id = run.id AND execution.step_id = 'finish') \
           FROM workflow_runs AS run WHERE run.company_id = $1 AND run.id = $2",
    )
    .bind(fixture.company.id)
    .bind(run_id)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!((run_state.as_str(), finishes), ("succeeded", 1));
}
