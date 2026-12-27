//! Phase 04 focused tests (`plan/.archive/07-external-event-triggers/04-authoring-ui-testing-and-observability.md`):
//! - `ui_triggers_authoring_pages_only_target_routed_paths_and_escape_hostile_html`
//! - `ui_triggers_authoring_rbac_per_unit_csrf_secret_custody_and_toggles`
//! - `triggers_inspector_and_dry_run_zero_mutation_metrics_and_work_attention`

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use axum::body::{Body, to_bytes};
use axum::extract::FromRef;
use axum::http::{Request, StatusCode};
use axum::routing::get;
use axum::{Json, Router, middleware};
use chrono::Utc;
use serde_json::json;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;
use uuid::Uuid;

use super::*;
use crate::adapters::crypto::argon2::ArgonPasswordHasher;
use crate::adapters::guarded_http::HttpDestinationPolicy;
use crate::adapters::http::pages::{
    MailboxUser, OneTimeSecretReveal, TriggersPage, WatcherCreateFormProps, WatcherDetailProps,
    WebhookCreateFormProps, WebhookDetailProps,
};
use crate::adapters::http::session::SessionAuthority;
use crate::adapters::http::{auth, auth_admission, security};
use crate::adapters::persistence::PostgresPersistence;
use crate::adapters::persistence::credentials::CredentialCipher;
use crate::adapters::persistence::department::PostgresDepartments;
use crate::adapters::persistence::test_support::{
    create_channel, insert_root_member, own_database, provisioning_templates,
};
use crate::adapters::persistence::workflow::schedule_test_support::{bind, publish, source};
use crate::adapters::persistence::workflow::triggers_admin::dry_run_watcher_with_fetcher;
use crate::adapters::workflow_change_watch::PostgresChangeWatchFetcher;
use crate::application::agent::{ActionEffect, ActionRecovery, ApprovedActionPolicy};
use crate::application::attention::AttentionPersistence;
use crate::application::integrations::unavailable::UnavailableIntegrations;
use crate::application::ports::channel::ChannelWrite;
use crate::application::ports::department::DepartmentWrite;
use crate::application::services::mcp_client::McpClient;
use crate::application::use_cases::agent::SpamScanning;
use crate::application::use_cases::department::DepartmentUseCases;
use crate::application::workflow::metrics::WorkflowMetricPersistence;
use crate::application::workflow::publication::ToolSnapshot;
use crate::application::workflow::registry::ToolContract;
use crate::application::workflow::trigger_admission::CompanyExecutionPolicy;
use crate::application::workflow::triggers_admin::{
    ChangeWatchPollInspectorRow, ChangeWatcherView, EligibleTriggerBinding,
    ExternalTriggersAdminStore, ReadOnlyOperationChoice, WatchSeenItemRow, WatcherDryRunResult,
    WebhookDeliveryInspectorRow, WebhookDryRunResult, WebhookTriggerView,
};
use crate::domain::entities::access_level::AccessLevel;
use crate::domain::entities::attention::{AttentionQuery, AttentionSourceKind, AttentionView};
use crate::domain::entities::company_member::{CompanyAccessRole, CompanyMembership};
use crate::domain::entities::schedule::ScheduleTimezone;
use crate::domain::entities::transport::PrincipalId;
use crate::domain::entities::user::User;
use crate::domain::entities::value_objects::EmailAddress;
use crate::domain::workflow::change_watch::{WatchPollOutcome, WatchSeenItemStatus};
use crate::domain::workflow::{
    ChangeWatchDiffModeKind, ChangeWatchSourceKind, ChangeWatcherId, CompanyId,
    ExternalTriggerStatus, TriggerConnectionSlug, TriggerOperationName, TriggerSlug, TypeName,
    WebhookTriggerId, WebhookVerifierKind, WorkflowBindingId,
};
use crate::entities::company::Company;
use crate::infra::config::AppConfig;
use crate::use_cases::channel::ChannelUseCases;
use crate::use_cases::company::{CompanyPersistence, CompanyUseCases, CompanyWrite};
use crate::use_cases::user::{UserPersistence, UserUseCases};

struct StubMcp;

#[async_trait]
impl McpClient for StubMcp {
    async fn shutdown(&self) -> AppResult<()> {
        Ok(())
    }
    fn validate_endpoint(&self, _: &crate::entities::mcp::McpEndpoint) -> AppResult<()> {
        Ok(())
    }
    async fn connect(
        &self,
        _: &crate::entities::mcp::McpEndpoint,
        _: Option<secrecy::SecretString>,
    ) -> AppResult<Box<dyn crate::application::services::mcp_client::McpSession>> {
        Err(AppError::Internal("unused".into()))
    }
    async fn connect_prepared(
        &self,
        _: &crate::entities::mcp::McpEndpoint,
        _: secrecy::SecretString,
        _: crate::application::services::mcp_client::McpPreparation,
    ) -> crate::application::services::mcp_client::McpPreparationResult<
        Box<dyn crate::application::services::mcp_client::McpSession>,
    > {
        Err(crate::application::services::mcp_client::McpPreparationFailure::Unavailable)
    }
}

#[derive(Clone)]
struct DenySandbox;

#[async_trait]
impl CompanyExecutionPolicy for DenySandbox {
    async fn allows_external_triggers(&self, _company: CompanyId) -> AppResult<bool> {
        Ok(false)
    }
}

#[derive(Clone)]
struct TestTriggersState {
    company_use_cases: Arc<CompanyUseCases>,
    channel_use_cases: Arc<ChannelUseCases>,
    user_use_cases: Arc<UserUseCases>,
    workflow: Arc<WorkflowServices>,
    config: Arc<AppConfig>,
}

impl FromRef<TestTriggersState> for Arc<CompanyUseCases> {
    fn from_ref(s: &TestTriggersState) -> Self {
        s.company_use_cases.clone()
    }
}
impl FromRef<TestTriggersState> for Arc<ChannelUseCases> {
    fn from_ref(s: &TestTriggersState) -> Self {
        s.channel_use_cases.clone()
    }
}
impl FromRef<TestTriggersState> for Arc<UserUseCases> {
    fn from_ref(s: &TestTriggersState) -> Self {
        s.user_use_cases.clone()
    }
}
impl FromRef<TestTriggersState> for Arc<WorkflowServices> {
    fn from_ref(s: &TestTriggersState) -> Self {
        s.workflow.clone()
    }
}
impl FromRef<TestTriggersState> for Arc<AppConfig> {
    fn from_ref(s: &TestTriggersState) -> Self {
        s.config.clone()
    }
}

fn route_matches(pattern: &str, path: &str) -> bool {
    let p: Vec<&str> = pattern.split('/').collect();
    let a: Vec<&str> = path.split('/').collect();
    p.len() == a.len()
        && p.iter()
            .zip(&a)
            .all(|(pat, act)| pat.starts_with('{') || pat == act)
}

async fn seed_user(p: &PostgresPersistence, username: &str, email: &str) -> User {
    p.create_user(username, email, "test-password-hash")
        .await
        .unwrap()
}

#[test]
fn ui_triggers_authoring_pages_only_target_routed_paths_and_escape_hostile_html() {
    let company_id = Uuid::new_v4();
    let hostile = concat!("<script>", "alert('xss')</script>\" onmouseover=\"x");
    let now = Utc::now();
    let company = Company {
        kind: crate::entities::company::CompanyKind::Production,
        source_company_id: None,
        sandbox_display: None,
        allow_agent_procedures: false,
        channel_defaults: Default::default(),
        id: company_id,
        user_id: Uuid::new_v4(),
        name: format!("Acme {hostile}"),
        slug: "acme".into(),
        avatar_url: None,
        created_at: now,
    };
    let email = EmailAddress::from("owner@example.com");
    let user = MailboxUser {
        id: Uuid::new_v4(),
        username: "owner",
        email: &email,
        avatar_url: None,
        is_operator: false,
        company_membership: CompanyMembership::Owner,
        administers_units: true,
    };
    let wh_id = WebhookTriggerId::new(Uuid::new_v4());
    let w_id = ChangeWatcherId::new(Uuid::new_v4());
    let binding_id = WorkflowBindingId::new(Uuid::new_v4());

    let webhook = WebhookTriggerView {
        id: wh_id,
        company_id: CompanyId::new(company_id),
        channel_id: Some(Uuid::new_v4()),
        desk_name: Some(format!("Billing {hostile}")),
        workflow_binding_id: binding_id,
        workflow_title: format!("Invoice Flow {hostile}"),
        binding_active: true,
        slug: TriggerSlug::parse("stripe-invoices").unwrap(),
        endpoint_key: "whk_0123456789abcdef0123456789abcdef".into(),
        verifier_kind: WebhookVerifierKind::StripeV1,
        verifier_config: json!({}),
        filter_rules: json!([]),
        input_projection: json!({}),
        idempotency_key_path: Some("$.id".into()),
        max_payload_bytes: 262_144,
        max_runs_per_minute: 60,
        has_primary_secret: true,
        has_secondary_secret: true,
        secondary_expires_at: Some(now + chrono::Duration::hours(12)),
        status: ExternalTriggerStatus::Active,
        last_fired_at: Some(now),
        last_refused_at: None,
        last_refusal_code: Some(format!("err_{hostile}")),
        created_at: now,
        updated_at: now,
    };

    let watcher = ChangeWatcherView {
        id: w_id,
        company_id: CompanyId::new(company_id),
        channel_id: Some(Uuid::new_v4()),
        desk_name: Some("Ops".into()),
        workflow_binding_id: binding_id,
        workflow_title: "Sync Tickets".into(),
        binding_active: true,
        slug: TriggerSlug::parse("linear-issues").unwrap(),
        source_kind: ChangeWatchSourceKind::HttpOperation,
        connection_slug: TriggerConnectionSlug::parse("linear-api").unwrap(),
        operation_name: TriggerOperationName::parse("list_issues").unwrap(),
        query_template_json: json!({"method": "GET", "path": "/issues?since={{today-7d}}"}),
        timezone: ScheduleTimezone::utc(),
        check_interval_seconds: 900,
        diff_mode: ChangeWatchDiffModeKind::ItemCollection,
        diff_config: json!({"items_path": "$.items", "item_id_path": "$.id"}),
        seed_without_firing: true,
        emit_on_no_change: false,
        baseline_seeded_at: Some(now),
        watched_items_count: 14,
        skipped_items_count: 2,
        max_runs_per_poll: 10,
        max_seen_items: 10_000,
        retention_days: 30,
        status: ExternalTriggerStatus::Paused,
        last_checked_at: Some(now),
        next_check_at: now,
        last_changed_at: None,
        last_error: Some(hostile.to_owned()),
        consecutive_failures: 3,
        consecutive_auth_failures: 3,
        last_refused_at: None,
        last_refusal_code: None,
        created_at: now,
        updated_at: now,
    };

    let delivery = WebhookDeliveryInspectorRow {
        id: Uuid::new_v4(),
        received_at: now,
        status: "admitted".into(),
        ignore_reason: None,
        last_error_class: None,
        last_error_detail: None,
        admitted_run_id: Some(Uuid::new_v4()),
        payload_preview: format!("{{\"msg\":\"{hostile}\"}}"),
    };
    let poll = ChangeWatchPollInspectorRow {
        id: Uuid::new_v4(),
        polled_at: now,
        outcome: WatchPollOutcome::Changed,
        items_fetched: 3,
        added_count: 1,
        updated_count: 1,
        removed_count: 0,
        runs_admitted: 1,
        admitted_run_id: Some(Uuid::new_v4()),
        refusal_code: None,
        error_detail: Some(hostile.to_owned()),
    };
    let skipped_run_id = Uuid::new_v4();
    let seen = WatchSeenItemRow {
        item_key: format!("KEY-{hostile}"),
        status: WatchSeenItemStatus::Skipped,
        skipped_by_run_id: Some(skipped_run_id),
        first_seen_at: now,
        last_seen_at: now,
    };
    let bindings = [EligibleTriggerBinding {
        binding_id,
        channel_id: Some(Uuid::new_v4()),
        desk_name: Some("Billing".into()),
        workflow_title: "Invoice Flow".into(),
        active: true,
    }];
    let ops = [ReadOnlyOperationChoice {
        source_kind: ChangeWatchSourceKind::HttpOperation,
        connection_slug: "linear-api".into(),
        operation_name: "list_issues".into(),
        is_integration_backed: false,
        summary: "HTTP: linear-api / list_issues".into(),
    }];

    let detail_no_reveal = pages::webhook_detail_pane(&WebhookDetailProps {
        company: &company,
        public_base_url: "https://app.example.test",
        webhook: &webhook,
        deliveries: std::slice::from_ref(&delivery),
        reveal: None,
        notice: None,
        error: None,
    });
    assert!(
        !detail_no_reveal.contains("whsec_super_secret"),
        "detail without reveal must never show secret"
    );

    let detail_with_reveal = pages::webhook_detail_pane(&WebhookDetailProps {
        company: &company,
        public_base_url: "https://app.example.test",
        webhook: &webhook,
        deliveries: std::slice::from_ref(&delivery),
        reveal: Some(OneTimeSecretReveal {
            title: "Created",
            plaintext_secret: "whsec_super_secret_one_time",
            webhook_url: "https://app.example.test/hooks/acme/whk_0123456789abcdef0123456789abcdef",
            grace_note: Some("24h grace"),
        }),
        notice: None,
        error: None,
    });
    assert!(detail_with_reveal.contains("whsec_super_secret_one_time"));

    let rendered = [
        pages::triggers_page(&TriggersPage {
            user: &user,
            company: &company,
            webhooks: std::slice::from_ref(&webhook),
            watchers: std::slice::from_ref(&watcher),
            selected_webhook_id: Some(wh_id.as_uuid()),
            selected_watcher_id: None,
            detail_html: &detail_no_reveal,
        }),
        detail_with_reveal,
        pages::webhook_create_form_pane(&WebhookCreateFormProps {
            company_id,
            bindings: &bindings,
            error: Some(hostile),
        }),
        pages::watcher_create_form_pane(&WatcherCreateFormProps {
            company_id,
            bindings: &bindings,
            operations: &ops,
            error: Some(hostile),
        }),
        pages::watcher_detail_pane(&WatcherDetailProps {
            company: &company,
            watcher: &watcher,
            polls: std::slice::from_ref(&poll),
            seen_items: std::slice::from_ref(&seen),
            notice: Some("ok"),
            error: None,
        }),
        pages::webhook_dry_run_fragment(&WebhookDryRunResult {
            binding_active: true,
            version_selectable: true,
            filter_matched: true,
            projected_input_preview: format!("{{\"x\":\"{hostile}\"}}"),
            schema_valid: false,
            schema_error: Some(hostile.to_owned()),
        }),
        pages::watcher_dry_run_fragment(&WatcherDryRunResult {
            binding_active: true,
            outcome_label: "changed (+1 / ~0 / -0)".into(),
            items_fetched: 1,
            added_keys: vec![hostile.to_owned()],
            updated_keys: vec![],
            removed_keys: vec![],
            sample_input_preview: "{}".into(),
            resolved_query_preview: "{}".into(),
        }),
    ]
    .join("\n");

    assert!(
        !rendered.contains(concat!("<script>", "alert")),
        "hostile script tag leaked unescaped"
    );
    assert!(
        rendered.contains(&format!(
            "/ui/workflow-runs?company_id={company_id}&amp;run_id={skipped_run_id}"
        )),
        "skipped seen-item row must render skipped_by_run_id link"
    );
    for banned in ["input-bordered", "select-bordered", "textarea-bordered"] {
        assert!(!rendered.contains(banned), "banned v4 class {banned}");
    }
    let targets: Vec<&str> = rendered
        .split('"')
        .filter(|tok| tok.starts_with("/ui/triggers"))
        .collect();
    assert!(
        targets.len() >= 10,
        "expected >=10 trigger links, got {targets:?}"
    );
    for target in targets {
        let path = target.split('?').next().unwrap_or(target);
        assert!(
            TRIGGER_UI_PATHS.iter().any(|pat| route_matches(pat, path)),
            "rendered link {path} is not routed in TRIGGER_UI_PATHS"
        );
    }
}

async fn make_app(
    p: &PostgresPersistence,
    sessions: Arc<SessionAuthority>,
    config: Arc<AppConfig>,
    workflow: Arc<WorkflowServices>,
) -> Router {
    let p_arc = Arc::new(p.clone());
    let state = TestTriggersState {
        company_use_cases: Arc::new(CompanyUseCases::new(p_arc.clone())),
        channel_use_cases: Arc::new(ChannelUseCases::new(
            p_arc.clone(),
            p_arc.clone(),
            p_arc.clone(),
            SpamScanning::Unavailable,
        )),
        user_use_cases: Arc::new(UserUseCases::new(
            Arc::new(ArgonPasswordHasher::default()),
            p_arc,
            config.auth_attempt_secret.clone(),
        )),
        workflow,
        config: config.clone(),
    };
    router_with_state::<TestTriggersState>()
        .with_state(state)
        .layer(middleware::from_fn_with_state(sessions, auth::require_auth))
        .layer(middleware::from_fn_with_state(
            config,
            security::browser_security,
        ))
        .layer(middleware::from_fn_with_state(
            Arc::new(auth_admission::AuthAdmission::new(vec![])),
            auth_admission::admit,
        ))
}

fn http_req(
    method: &str,
    uri: &str,
    cookie: &str,
    body: &str,
    origin: Option<&str>,
) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "localhost:3000")
        .header("cookie", format!("session={cookie}"))
        .header("content-type", "application/x-www-form-urlencoded");
    if let Some(orig) = origin {
        builder = builder.header("origin", orig);
    }
    builder.body(Body::from(body.to_owned())).unwrap()
}

async fn response_text(resp: axum::response::Response) -> String {
    let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn ui_triggers_authoring_rbac_per_unit_csrf_secret_custody_and_toggles() {
    let Some(db) = own_database().await else {
        return;
    };
    let p =
        PostgresPersistence::with_credential_cipher(db.pool.clone(), CredentialCipher::for_test());
    let mut cfg = AppConfig::for_test();
    cfg.app_domain_name = "localhost:3000".into();
    let config = Arc::new(cfg);
    let sessions = Arc::new(SessionAuthority::new(&config, Arc::new(p.clone())));
    let workflow = WorkflowServices::for_triggers_test(
        p.clone(),
        HttpDestinationPolicy::default(),
        Arc::new(StubMcp),
    );
    let app = make_app(&p, sessions.clone(), config.clone(), workflow).await;

    let owner = seed_user(&p, "trig_owner", "trig-owner@example.test").await;
    let plain_member = seed_user(&p, "trig_member", "trig-member@example.test").await;
    let outsider = seed_user(&p, "trig_outsider", "trig-outsider@example.test").await;
    let desk_a_mgr = seed_user(&p, "trig_mgr_a", "trig-mgr-a@example.test").await;

    let company = CompanyPersistence::create(
        &p,
        owner.id,
        CompanyWrite {
            name: "Trigger Corp".into(),
            slug: format!("trig-{}", Uuid::new_v4().simple()),
            ..Default::default()
        },
    )
    .await
    .unwrap();

    // Add plain_member and desk_a_mgr as ordinary company members first.
    insert_root_member(
        &db.pool,
        CompanyId::new(company.id),
        plain_member.id,
        CompanyAccessRole::Member,
        AccessLevel::PUBLIC,
    )
    .await;
    insert_root_member(
        &db.pool,
        CompanyId::new(company.id),
        desk_a_mgr.id,
        CompanyAccessRole::Member,
        AccessLevel::PUBLIC,
    )
    .await;

    let mgr_a_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(company.id)
    .bind(desk_a_mgr.id)
    .fetch_one(&db.pool)
    .await
    .unwrap();

    let dept_cases = DepartmentUseCases::new(
        Arc::new(p.clone()),
        Arc::new(PostgresDepartments::new(
            p.clone(),
            provisioning_templates(),
        )),
    );
    let dept_a = dept_cases
        .create_department(
            owner.id,
            company.id,
            DepartmentWrite {
                name: "Unit A".into(),
                slug: "unit-a".into(),
                ..Default::default()
            },
            Some(PrincipalId::new(mgr_a_principal)),
        )
        .await
        .unwrap();
    let dept_b = dept_cases
        .create_department(
            owner.id,
            company.id,
            DepartmentWrite {
                name: "Unit B".into(),
                slug: "unit-b".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();

    let desk_a = create_channel(
        &p,
        company.id,
        ChannelWrite {
            name: "Desk A".into(),
            slug: "desk-a".into(),
            department_id: Some(dept_a.id),
            enabled: true,
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();
    let desk_b = create_channel(
        &p,
        company.id,
        ChannelWrite {
            name: "Desk B".into(),
            slug: "desk-b".into(),
            department_id: Some(dept_b.id),
            enabled: true,
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();

    let version = publish(&p, company.id, owner.id, source(None)).await;
    let binding_co = bind(
        &p,
        company.id,
        owner.id,
        version,
        RelatedAssociation::Company,
        None,
    )
    .await;
    let binding_a = bind(
        &p,
        company.id,
        owner.id,
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk_a.id)),
        None,
    )
    .await;
    let binding_b = bind(
        &p,
        company.id,
        owner.id,
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk_b.id)),
        None,
    )
    .await;

    let owner_cookie = sessions.cookie(&owner).await.unwrap().value().to_owned();
    let member_cookie = sessions
        .cookie(&plain_member)
        .await
        .unwrap()
        .value()
        .to_owned();
    let outsider_cookie = sessions.cookie(&outsider).await.unwrap().value().to_owned();
    let mgr_a_cookie = sessions
        .cookie(&desk_a_mgr)
        .await
        .unwrap()
        .value()
        .to_owned();

    // 1. Plain member & outsider MUST receive 404 on /ui/triggers!
    for cookie in [&member_cookie, &outsider_cookie] {
        let resp = app
            .clone()
            .oneshot(http_req(
                "GET",
                &format!("/ui/triggers?company_id={}", company.id),
                cookie,
                "",
                None,
            ))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    // 2. Cross-origin CSRF cookie POST MUST be rejected with 403 FORBIDDEN by browser_security!
    let csrf_resp = app
        .clone()
        .oneshot(http_req(
            "POST",
            &format!("/ui/triggers/webhooks?company_id={}", company.id),
            &owner_cookie,
            &format!(
                "slug=csrf-test&workflow_binding_id={}&verifier_kind=stripe_v1&max_runs_per_minute=60",
                binding_co.as_uuid()
            ),
            Some("https://foreign.example"),
        ))
        .await
        .unwrap();
    assert_eq!(csrf_resp.status(), StatusCode::FORBIDDEN);

    // 3. Owner creates a company-wide webhook AND a Desk B webhook -> one-time reveal + Cache-Control: no-store!
    let create_co = app
        .clone()
        .oneshot(http_req(
            "POST",
            &format!("/ui/triggers/webhooks?company_id={}", company.id),
            &owner_cookie,
            &format!(
                "slug=co-github&workflow_binding_id={}&verifier_kind=github_sha256&max_runs_per_minute=60",
                binding_co.as_uuid()
            ),
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert_eq!(create_co.status(), StatusCode::OK);
    assert_eq!(
        create_co
            .headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store"),
        "one-time secret reveal must send Cache-Control: no-store"
    );
    let create_html = response_text(create_co).await;
    assert!(create_html.contains("webhook-secret-reveal"));
    // Finding 03 #14: the reveal opts out of htmx's history cache, so the plaintext secret is
    // never written to localStorage by a later history-pushing navigation.
    assert!(
        create_html.contains(r#"id="webhook-secret-reveal" role="status" hx-history="false""#),
        "the secret reveal must carry hx-history=\"false\""
    );
    assert!(create_html.contains(&format!("/hooks/{}/whk_", company.slug)));
    let secret_marker = r#"aria-label="One-time webhook signing secret""#;
    assert!(create_html.contains(secret_marker));
    let secret_prefix = r#"<input type="text" readonly value=""#;
    let first_secret: String = create_html
        .split(secret_prefix)
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();
    assert!(
        first_secret.len() >= 32,
        "generated secret must be high-entropy"
    );

    let co_wh_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_webhook_triggers WHERE company_id = $1 AND slug = 'co-github'",
    )
    .bind(company.id)
    .fetch_one(&db.pool)
    .await
    .unwrap();

    // Subsequent GET NEVER renders the plaintext secret or enc:v2 envelope!
    let get_co = app
        .clone()
        .oneshot(http_req(
            "GET",
            &format!("/ui/triggers/webhooks/{co_wh_id}?company_id={}", company.id),
            &owner_cookie,
            "",
            None,
        ))
        .await
        .unwrap();
    assert_eq!(get_co.status(), StatusCode::OK);
    let get_html = response_text(get_co).await;
    assert!(
        !get_html.contains(&first_secret),
        "GET must never re-display signing secret"
    );
    assert!(
        !get_html.contains("enc:v2:"),
        "GET must never render secret envelopes"
    );

    // Rotate secret with 24h grace -> no-store, reveals distinct new secret + dual-secret countdown!
    let rot = app
        .clone()
        .oneshot(http_req(
            "POST",
            &format!(
                "/ui/triggers/webhooks/{co_wh_id}/rotate?company_id={}",
                company.id
            ),
            &owner_cookie,
            "grace_hours=24",
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert_eq!(rot.status(), StatusCode::OK);
    assert_eq!(
        rot.headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let rot_html = response_text(rot).await;
    let second_secret: String = rot_html
        .split(secret_prefix)
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();
    assert_ne!(second_secret, first_secret);
    assert!(rot_html.contains("Dual-secret rotation active"));

    // Subsequent GET renders neither first nor second secret!
    let get_after_rot = response_text(
        app.clone()
            .oneshot(http_req(
                "GET",
                &format!("/ui/triggers/webhooks/{co_wh_id}?company_id={}", company.id),
                &owner_cookie,
                "",
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert!(!get_after_rot.contains(&first_secret));
    assert!(!get_after_rot.contains(&second_secret));

    // Create Desk B webhook as owner.
    let create_b = app
        .clone()
        .oneshot(http_req(
            "POST",
            &format!("/ui/triggers/webhooks?company_id={}", company.id),
            &owner_cookie,
            &format!(
                "slug=desk-b-hook&workflow_binding_id={}&verifier_kind=github_sha256&max_runs_per_minute=60",
                binding_b.as_uuid()
            ),
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert_eq!(create_b.status(), StatusCode::OK);
    let b_wh_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM workflow_webhook_triggers WHERE company_id = $1 AND slug = 'desk-b-hook'",
    )
    .bind(company.id)
    .fetch_one(&db.pool)
    .await
    .unwrap();

    // 4. Per-unit RBAC (F1): Desk A manager CAN create on Desk A, CANNOT touch Desk B or company-wide!
    let create_a = app
        .clone()
        .oneshot(http_req(
            "POST",
            &format!("/ui/triggers/webhooks?company_id={}", company.id),
            &mgr_a_cookie,
            &format!(
                "slug=desk-a-hook&workflow_binding_id={}&verifier_kind=linear_sha256&max_runs_per_minute=30",
                binding_a.as_uuid()
            ),
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert_eq!(create_a.status(), StatusCode::OK);

    for forbidden_id in [co_wh_id, b_wh_id] {
        let r_get = app
            .clone()
            .oneshot(http_req(
                "GET",
                &format!(
                    "/ui/triggers/webhooks/{forbidden_id}?company_id={}",
                    company.id
                ),
                &mgr_a_cookie,
                "",
                None,
            ))
            .await
            .unwrap();
        assert_eq!(
            r_get.status(),
            StatusCode::NOT_FOUND,
            "Desk A mgr must get 404 on GET"
        );

        let r_rot = app
            .clone()
            .oneshot(http_req(
                "POST",
                &format!(
                    "/ui/triggers/webhooks/{forbidden_id}/rotate?company_id={}",
                    company.id
                ),
                &mgr_a_cookie,
                "grace_hours=0",
                Some("http://localhost:3000"),
            ))
            .await
            .unwrap();
        assert_eq!(
            r_rot.status(),
            StatusCode::NOT_FOUND,
            "Desk A mgr must get 404 on rotate"
        );

        let r_del = app
            .clone()
            .oneshot(http_req(
                "DELETE",
                &format!(
                    "/ui/triggers/webhooks/{forbidden_id}?company_id={}",
                    company.id
                ),
                &mgr_a_cookie,
                "",
                Some("http://localhost:3000"),
            ))
            .await
            .unwrap();
        assert_eq!(
            r_del.status(),
            StatusCode::NOT_FOUND,
            "Desk A mgr must get 404 on delete"
        );
    }

    // 5. Blueprint-imported secretless webhook activation guard (F2): returns 400 before rotate, 200 after!
    let bp_wh_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_webhook_triggers \
         (id, company_id, channel_id, workflow_binding_id, slug, endpoint_key, verifier_kind, \
          encrypted_primary_secret, status) \
         VALUES ($1, $2, NULL, $3, 'bp-imported', 'whk_blueprintimportedkey0123456789abcd', \
                 'standard_webhooks_v1', NULL, 'paused')",
    )
    .bind(bp_wh_id)
    .bind(company.id)
    .bind(binding_co.as_uuid())
    .execute(&db.pool)
    .await
    .unwrap();

    let act_before = app
        .clone()
        .oneshot(http_req(
            "POST",
            &format!(
                "/ui/triggers/webhooks/{bp_wh_id}/toggle?company_id={}",
                company.id
            ),
            &owner_cookie,
            "action=activate",
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert_eq!(
        act_before.status(),
        StatusCode::BAD_REQUEST,
        "activating secretless Blueprint webhook must return 400"
    );

    let rot_bp = app
        .clone()
        .oneshot(http_req(
            "POST",
            &format!(
                "/ui/triggers/webhooks/{bp_wh_id}/rotate?company_id={}",
                company.id
            ),
            &owner_cookie,
            "grace_hours=0",
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert_eq!(rot_bp.status(), StatusCode::OK);

    let act_after = app
        .clone()
        .oneshot(http_req(
            "POST",
            &format!(
                "/ui/triggers/webhooks/{bp_wh_id}/toggle?company_id={}",
                company.id
            ),
            &owner_cookie,
            "action=activate",
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert_eq!(act_after.status(), StatusCode::OK);

    // Pre-parse size caps on /dry-run reject oversized payload & headers before JSON parsing.
    let huge_payload = format!(
        "sample_payload={}",
        "a".repeat(MAX_DRY_RUN_PAYLOAD_BYTES + 1)
    );
    let dry_big_payload = app
        .clone()
        .oneshot(http_req(
            "POST",
            &format!(
                "/ui/triggers/webhooks/{bp_wh_id}/dry-run?company_id={}",
                company.id
            ),
            &owner_cookie,
            &huge_payload,
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert_eq!(dry_big_payload.status(), StatusCode::OK);
    let dry_big_payload_body = String::from_utf8(
        to_bytes(dry_big_payload.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(
        dry_big_payload_body.contains("Sample payload exceeds maximum size"),
        "expected pre-parse payload cap error fragment, got: {dry_big_payload_body}"
    );

    let huge_headers = format!(
        "sample_payload=%7B%7D&sample_headers={}",
        "b".repeat(MAX_DRY_RUN_HEADERS_BYTES + 1)
    );
    let dry_big_headers = app
        .clone()
        .oneshot(http_req(
            "POST",
            &format!(
                "/ui/triggers/webhooks/{bp_wh_id}/dry-run?company_id={}",
                company.id
            ),
            &owner_cookie,
            &huge_headers,
            Some("http://localhost:3000"),
        ))
        .await
        .unwrap();
    assert_eq!(dry_big_headers.status(), StatusCode::OK);
    let dry_big_headers_body = String::from_utf8(
        to_bytes(dry_big_headers.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(
        dry_big_headers_body.contains("Sample headers exceed maximum size"),
        "expected pre-parse header cap error fragment, got: {dry_big_headers_body}"
    );
}

#[tokio::test]
async fn triggers_inspector_and_dry_run_zero_mutation_metrics_and_work_attention() {
    let Some(db) = own_database().await else {
        return;
    };
    let p =
        PostgresPersistence::with_credential_cipher(db.pool.clone(), CredentialCipher::for_test());
    let owner = seed_user(&p, "insp_owner", "insp-owner@example.test").await;
    let company = CompanyPersistence::create(
        &p,
        owner.id,
        CompanyWrite {
            name: "Inspector Corp".into(),
            slug: format!("insp-{}", Uuid::new_v4().simple()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let desk = create_channel(
        &p,
        company.id,
        ChannelWrite {
            name: "Ops Desk".into(),
            slug: "ops-desk".into(),
            enabled: true,
            ..ChannelWrite::default()
        },
    )
    .await
    .unwrap();

    let strict_schema = json!({
        "type": "object",
        "required": ["order_id"],
        "properties": {
            "order_id": {"type": "string"}
        }
    });
    let version = publish(&p, company.id, owner.id, source(Some(strict_schema))).await;
    let binding = bind(
        &p,
        company.id,
        owner.id,
        version,
        RelatedAssociation::Channel(RelatedChannelId::new(desk.id)),
        None,
    )
    .await;

    let scope = TriggerAuthoringScope {
        company_id: CompanyId::new(company.id),
        allow_company_wide: true,
        authorized_desk_ids: vec![desk.id],
    };

    // 1. Webhook creation + redacted raw_payload delivery preview + zero-mutation dry run!
    let created_wh = p
        .create_webhook(
            &scope,
            CreateWebhookTriggerInput {
                workflow_binding_id: binding,
                slug: TriggerSlug::parse("orders-hook").unwrap(),
                verifier_kind: WebhookVerifierKind::StandardWebhooksV1,
                verifier_config: json!({}),
                filter_rules: json!([{"path": "$.event", "op": "eq", "value": "order.created"}]),
                input_projection: json!({"order_id": "$.data.id"}),
                idempotency_key_path: Some("$.id".into()),
                max_runs_per_minute: 60,
            },
        )
        .await
        .unwrap();

    let deliv_id = Uuid::new_v4();
    let raw = br#"{"event":"order.created","api_key":"super-secret-api-key","token":"tok-999","data":{"id":"ORD-42"}}"#;
    // Ingress stores the preview with the delivery (finding 03 #16); the inspector reads it.
    let preview = crate::adapters::redaction::sanitize_json_preview(
        &serde_json::from_slice(raw).unwrap(),
        crate::adapters::redaction::PAYLOAD_PREVIEW_BYTES,
    );
    sqlx::query(
        "INSERT INTO workflow_webhook_deliveries \
         (id, company_id, trigger_id, idempotency_key, correlation_id, raw_payload, \
          content_hash, status, ignore_reason, processed_at, payload_preview) \
         VALUES ($1, $2, $3, 'evt-secret-1', $4, $5, $6, 'ignored', 'rate_limited', clock_timestamp(), $7)",
    )
    .bind(deliv_id)
    .bind(company.id)
    .bind(created_wh.trigger.id.as_uuid())
    .bind(Uuid::new_v4())
    .bind(raw.as_slice())
    .bind([7u8; 32].as_slice())
    .bind(preview)
    .execute(&db.pool)
    .await
    .unwrap();

    let inspector_rows = p
        .list_recent_webhook_deliveries(&scope, created_wh.trigger.id, 50)
        .await
        .unwrap();
    assert_eq!(inspector_rows.len(), 1);
    assert!(inspector_rows[0].payload_preview.contains("ORD-42"));
    assert!(
        !inspector_rows[0]
            .payload_preview
            .contains("super-secret-api-key")
    );
    assert!(!inspector_rows[0].payload_preview.contains("tok-999"));

    let dry_ok = p
        .dry_run_webhook(
            &scope,
            created_wh.trigger.id,
            &json!({"event": "order.created", "data": {"id": "ORD-100"}}),
            &json!({}),
        )
        .await
        .unwrap();
    assert!(dry_ok.filter_matched);
    assert!(dry_ok.schema_valid);
    assert!(dry_ok.binding_active);
    assert!(dry_ok.version_selectable);

    let dry_bad_schema = p
        .dry_run_webhook(
            &scope,
            created_wh.trigger.id,
            &json!({"event": "order.created", "data": {}}),
            &json!({}),
        )
        .await
        .unwrap();
    assert!(dry_bad_schema.filter_matched);
    assert!(!dry_bad_schema.schema_valid);
    assert!(dry_bad_schema.schema_error.is_some());

    let (deliv_cnt, firing_cnt, run_cnt): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM workflow_webhook_deliveries WHERE company_id = $1), \
                (SELECT COUNT(*) FROM workflow_external_trigger_firings WHERE company_id = $1), \
                (SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1)",
    )
    .bind(company.id)
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!((deliv_cnt, firing_cnt, run_cnt), (1, 0, 0));

    // 2. Live HTTP server + read-only HTTP operation + change-watcher + zero-mutation dry run!
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_clone = Arc::clone(&hits);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let origin = format!("http://127.0.0.1:{}", addr.port());
    let server_stop = CancellationToken::new();
    let server_stop_bg = server_stop.clone();
    tokio::spawn(async move {
        let app = Router::new().route(
            "/items",
            get(move || {
                let c = Arc::clone(&hits_clone);
                async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    Json(json!({
                        "items": [
                            {"id": "W-1", "title": "First"},
                            {"id": "W-2", "title": "Second", "secret": "leak-me-not"}
                        ]
                    }))
                }
            }),
        );
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                server_stop_bg.cancelled().await;
            })
            .await;
    });

    let root_dept: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND is_root LIMIT 1")
            .bind(company.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();
    let conn_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_http_connections \
         (id, company_id, unit_id, slug, origin, bearer, enabled) \
         VALUES ($1, $2, $3, 'dryrun-api', $4, false, true)",
    )
    .bind(conn_id)
    .bind(company.id)
    .bind(root_dept)
    .bind(&origin)
    .execute(&db.pool)
    .await
    .unwrap();
    let snapshot = ToolSnapshot {
        workflow: None,
        company_id: CompanyId::new(company.id),
        contract: ToolContract {
            name: TypeName::parse("list_items").unwrap(),
            connection: None,
            input_schema: json!({"type": "object"}),
            output_schema: json!({"type": "object"}),
        },
        policy: ApprovedActionPolicy {
            capability: TypeName::parse("http.request").unwrap(),
            policy_revision: 1,
            effect: ActionEffect::Read,
            recovery: ActionRecovery::Reconcile,
        },
    };
    sqlx::query(
        "INSERT INTO workflow_http_operations \
         (company_id, connection_id, name, snapshot, approval_required) \
         VALUES ($1, $2, 'list_items', $3, false)",
    )
    .bind(company.id)
    .bind(conn_id)
    .bind(serde_json::to_value(snapshot).unwrap())
    .execute(&db.pool)
    .await
    .unwrap();

    let ops = p.list_read_only_operations(&scope).await.unwrap();
    assert!(
        ops.iter()
            .any(|o| o.connection_slug == "dryrun-api" && o.operation_name == "list_items")
    );

    let watcher = p
        .create_watcher(
            &scope,
            CreateChangeWatcherInput {
                workflow_binding_id: binding,
                slug: TriggerSlug::parse("watch-items").unwrap(),
                source_kind: ChangeWatchSourceKind::HttpOperation,
                connection_slug: TriggerConnectionSlug::parse("dryrun-api").unwrap(),
                operation_name: TriggerOperationName::parse("list_items").unwrap(),
                query_template_json: json!({"method": "GET", "path": "/items?day={{today}}"}),
                timezone: ScheduleTimezone::utc(),
                check_interval_seconds: 300,
                diff_mode: ChangeWatchDiffModeKind::ItemCollection,
                diff_config: json!({"items_path": "$.items", "item_id_path": "$.id"}),
                seed_without_firing: false,
                emit_on_no_change: false,
                max_runs_per_poll: 10,
            },
        )
        .await
        .unwrap();

    let w1_digest = crate::application::workflow::change_diff::canonical_json_digest(
        &json!({"id": "W-1", "title": "First"}),
        &[],
    );
    sqlx::query(
        "INSERT INTO watch_seen_items (company_id, watcher_id, item_key, content_digest, status) \
         VALUES ($1, $2, 'W-1', $3, 'skipped')",
    )
    .bind(company.id)
    .bind(watcher.id.as_uuid())
    .bind(w1_digest.as_slice())
    .execute(&db.pool)
    .await
    .unwrap();
    let paused = p.pause_watcher(&scope, watcher.id).await.unwrap();
    assert_eq!(paused.status, ExternalTriggerStatus::Paused);

    // Run zero-mutation live dry-run on the PAUSED watcher!
    let fetcher = PostgresChangeWatchFetcher::new(
        p.clone(),
        HttpDestinationPolicy::new([origin.clone()]).unwrap(),
        Arc::new(StubMcp),
        Arc::new(UnavailableIntegrations),
    );
    let cancel = CancellationToken::new();
    let dry = dry_run_watcher_with_fetcher(&p, &fetcher, &scope, watcher.id, &cancel)
        .await
        .unwrap();
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert_eq!(dry.items_fetched, 2);
    assert_eq!(dry.added_keys, vec!["W-2"]);
    assert!(
        !dry.sample_input_preview.contains("leak-me-not"),
        "dry-run preview must scrub sensitive keys"
    );

    let (seen_cnt, skipped_cnt, poll_cnt, runs_after_dry): (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM watch_seen_items WHERE company_id = $1 AND watcher_id = $2), \
                (SELECT COUNT(*) FROM watch_seen_items WHERE company_id = $1 AND watcher_id = $2 AND status = 'skipped'), \
                (SELECT COUNT(*) FROM workflow_change_watch_polls WHERE company_id = $1 AND watcher_id = $2), \
                (SELECT COUNT(*) FROM workflow_runs WHERE company_id = $1)",
    )
    .bind(company.id)
    .bind(watcher.id.as_uuid())
    .fetch_one(&db.pool)
    .await
    .unwrap();
    assert_eq!(
        (seen_cnt, skipped_cnt, poll_cnt, runs_after_dry),
        (1, 1, 0, 0)
    );

    // Sandbox policy blocks dry-run with ZERO HTTP calls!
    let sandbox_fetcher = PostgresChangeWatchFetcher::new(
        p.clone(),
        HttpDestinationPolicy::new([origin]).unwrap(),
        Arc::new(StubMcp),
        Arc::new(UnavailableIntegrations),
    )
    .with_execution_policy(Arc::new(DenySandbox));
    let sb_err = dry_run_watcher_with_fetcher(&p, &sandbox_fetcher, &scope, watcher.id, &cancel)
        .await
        .unwrap_err();
    assert!(sb_err.to_string().contains("sandbox"));
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "sandbox dry run must make 0 HTTP calls"
    );

    let reset = p
        .reset_watcher_skipped_items(&scope, watcher.id, Some("W-1"))
        .await
        .unwrap();
    assert_eq!(reset, 1);

    // 3. Metrics & /ui/work Attention visibility (auto-paused watcher + external refusals)!
    sqlx::query(
        "UPDATE workflow_change_watchers \
         SET status = 'paused', consecutive_auth_failures = 3, backoff_until = NULL, \
             lease_owner_worker_id = NULL, lease_generation = NULL, lease_expires_at = NULL \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company.id)
    .bind(watcher.id.as_uuid())
    .execute(&db.pool)
    .await
    .unwrap();

    let overdue_watcher = p
        .create_watcher(
            &scope,
            CreateChangeWatcherInput {
                workflow_binding_id: binding,
                slug: TriggerSlug::parse("watch-overdue").unwrap(),
                source_kind: ChangeWatchSourceKind::HttpOperation,
                connection_slug: TriggerConnectionSlug::parse("dryrun-api").unwrap(),
                operation_name: TriggerOperationName::parse("list_items").unwrap(),
                query_template_json: json!({"method": "GET", "path": "/items"}),
                timezone: ScheduleTimezone::utc(),
                check_interval_seconds: 300,
                diff_mode: ChangeWatchDiffModeKind::WholeSnapshotHash,
                diff_config: json!({}),
                seed_without_firing: true,
                emit_on_no_change: false,
                max_runs_per_poll: 10,
            },
        )
        .await
        .unwrap();
    sqlx::query(
        "UPDATE workflow_change_watchers \
         SET next_check_at = clock_timestamp() - interval '90 seconds' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(company.id)
    .bind(overdue_watcher.id.as_uuid())
    .execute(&db.pool)
    .await
    .unwrap();

    let metrics = p.workflow_metrics().await.unwrap();
    assert!(
        metrics.change_watchers_auto_paused >= 1.0,
        "expected >=1 auto-paused watcher in metrics, got {}",
        metrics.change_watchers_auto_paused
    );
    assert!(
        metrics.change_watch_lag_seconds >= 60.0,
        "expected >=60s watcher lag in metrics, got {}",
        metrics.change_watch_lag_seconds
    );

    let owner_principal: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
            .bind(company.id)
            .bind(owner.id)
            .fetch_one(&db.pool)
            .await
            .unwrap();

    let admin_page = p
        .list_attention(AttentionQuery {
            company_id: company.id,
            principal_id: PrincipalId::new(owner_principal),
            visible_channel_ids: &[desk.id],
            manager: true,
            company_items: true,
            direct_items: true,
            view: AttentionView::TeamWork,
            cursor: None,
            limit: 50,
        })
        .await
        .unwrap();

    let paused_item = admin_page
        .items
        .iter()
        .find(|i| {
            i.source_kind == AttentionSourceKind::TriggerPaused
                && i.source_id == watcher.id.as_uuid()
        })
        .expect("auto-paused watcher must appear in /ui/work team_work");
    assert_eq!(
        paused_item.href.as_deref(),
        Some(
            format!(
                "/ui/triggers?company_id={}&watcher_id={}",
                company.id,
                watcher.id.as_uuid()
            )
            .as_str()
        )
    );

    let refusal_item = admin_page
        .items
        .iter()
        .find(|i| {
            i.source_kind == AttentionSourceKind::BindingRefusal && i.source_id == binding.as_uuid()
        })
        .expect("external webhook refusal must surface in /ui/work BindingRefusal");
    assert!(refusal_item.next_action.contains("rate_limited"));

    let member_page = p
        .list_attention(AttentionQuery {
            company_id: company.id,
            principal_id: PrincipalId::new(owner_principal),
            visible_channel_ids: &[desk.id],
            manager: false,
            company_items: false,
            direct_items: false,
            view: AttentionView::TeamWork,
            cursor: None,
            limit: 50,
        })
        .await
        .unwrap();
    let member_paused = member_page
        .items
        .iter()
        .find(|i| {
            i.source_kind == AttentionSourceKind::TriggerPaused
                && i.source_id == watcher.id.as_uuid()
        })
        .expect("watcher row visible on desk");
    assert_eq!(
        member_paused.href, None,
        "non-manager must not receive /ui/triggers link"
    );

    server_stop.cancel();
}

#[path = "signing_tests.rs"]
mod signing;
