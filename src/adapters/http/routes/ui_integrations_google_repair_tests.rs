use super::*;
use crate::adapters::persistence::integrations::renewal_tests::commit_proxy::{CommitProxy, Fault};
use crate::domain::integrations::GrantRevision;
use axum::{extract::State, http::HeaderMap};

const DISCOVER: &str = "/ui/integrations/google-mcp/discover";

fn google_http(journey: Arc<Journey>) -> Router {
    use super::super::super::google;
    use crate::adapters::http::{auth, security};
    let sessions = Arc::new(SessionAuthority::new(
        &journey.env.config,
        journey.env.persistence.clone(),
    ));
    let discover_sessions = sessions.clone();
    Router::new()
        .route(
            DISCOVER,
            post(
                move |State(journey): State<Arc<Journey>>,
                      user: AuthenticatedUser,
                      headers: HeaderMap,
                      form: Form<google::DiscoveryForm>| {
                    let sessions = discover_sessions.clone();
                    async move {
                        google::discover(
                            journey.env.workspace(&journey.fixture, user.id),
                            State(sessions),
                            headers,
                            form,
                        )
                        .await
                    }
                },
            ),
        )
        .route(
            "/ui/integrations/google-mcp/{connection}/review",
            axum::routing::get(
                |State(journey): State<Arc<Journey>>,
                 user: AuthenticatedUser,
                 path: Path<Uuid>,
                 query: Query<google::ReviewQuery>| async move {
                    google::review_page(
                        journey.env.workspace(&journey.fixture, user.id),
                        State(journey.env.integration_bindings.clone()),
                        path,
                        query,
                    )
                    .await
                },
            )
            .post(
                |State(journey): State<Arc<Journey>>,
                 user: AuthenticatedUser,
                 path: Path<Uuid>,
                 form: Form<google::ReviewForm>| async move {
                    google::review_submit(
                        journey.env.workspace(&journey.fixture, user.id),
                        path,
                        form,
                    )
                    .await
                },
            ),
        )
        .route(
            "/ui/integrations/google-mcp/{connection}/reset",
            post(
                |State(journey): State<Arc<Journey>>,
                 user: AuthenticatedUser,
                 path: Path<Uuid>,
                 form: Form<google::ResetForm>| async move {
                    google::reset(
                        journey.env.workspace(&journey.fixture, user.id),
                        State(journey.env.integration_bindings.clone()),
                        path,
                        form,
                    )
                    .await
                },
            ),
        )
        .with_state(journey.clone())
        .layer(axum::middleware::from_fn_with_state(
            sessions,
            auth::require_auth,
        ))
        .layer(axum::middleware::from_fn_with_state(
            journey.env.config.clone(),
            security::browser_security,
        ))
}

fn same_origin(mut headers: HeaderMap) -> HeaderMap {
    headers.insert(header::HOST, "localhost".parse().unwrap());
    headers.insert(header::ORIGIN, "http://localhost".parse().unwrap());
    headers
}

#[tokio::test]
async fn gmail_mcp_consent_google_routes_deny_foreign_ids_and_require_listing_owner() {
    let journey = Arc::new(Journey::new().await);
    let f = &journey.fixture;
    let delegation = f.delegation().await;
    let install = journey
        .install(f.owner.id, delegation.unit.as_uuid())
        .await
        .unwrap();
    let id = Uuid::parse_str(
        install.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap(),
    )
    .unwrap();
    let pending = journey.current(id).await;
    let proposal = journey.proposal(&pending).await;
    let account = journey.account().await;
    journey
        .confirm(proposal.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let router = google_http(journey.clone());
    let owner = same_origin(journey.headers.clone());
    let delegate = same_origin(owner_headers(&journey, &delegation.lead).await);
    let foreign = same_origin(owner_headers(&journey, &f.stranger).await);
    let proposal_id = proposal.id.to_string();
    let listing = [("proposal", proposal_id.as_str())];
    let before = journey.server.counts();
    for headers in [&delegate, &foreign] {
        let (status, _) = form_request(&router, headers, "POST", DISCOVER, &listing).await;
        assert!(
            matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
            "{status}"
        );
    }
    assert_eq!(journey.server.counts(), before);
    assert_eq!(
        form_request(&router, &owner, "POST", DISCOVER, &listing)
            .await
            .0,
        StatusCode::OK
    );
    let discovered = journey.current(id).await;
    let (review, reset) = (
        format!("/ui/integrations/google-mcp/{id}/review"),
        format!("/ui/integrations/google-mcp/{id}/reset"),
    );
    let revision = discovered.revision.to_string();
    let foreign_company = f.foreign.id.to_string();
    let company = f.company.id.to_string();
    let review_form = |company| {
        [
            ("company_id", company),
            ("expected_revision", revision.as_str()),
            ("selection", "get_message:"),
        ]
    };
    let reset_form = |company| {
        [
            ("company_id", company),
            ("expected_revision", revision.as_str()),
        ]
    };
    let (status, body) = form_request(
        &router,
        &foreign,
        "GET",
        &format!("{review}?company_id={foreign_company}"),
        &[],
    )
    .await;
    assert!(
        matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{status}"
    );
    assert!(!body.contains("get_message"));
    for (path, fields) in [
        (review.as_str(), review_form(&foreign_company).to_vec()),
        (reset.as_str(), reset_form(&foreign_company).to_vec()),
    ] {
        let (status, _) = form_request(&router, &foreign, "POST", path, &fields).await;
        assert!(
            matches!(status, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
            "{status}"
        );
    }
    assert_eq!(journey.current(id).await.revision, discovered.revision);
    let (status, body) = form_request(
        &router,
        &delegate,
        "GET",
        &format!("{review}?company_id={company}"),
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("get_message"));
    assert_eq!(
        form_request(&router, &delegate, "POST", &review, &review_form(&company))
            .await
            .0,
        StatusCode::SEE_OTHER
    );
    let reviewed = journey.current(id).await;
    assert_eq!(reviewed.tool_grants.len(), 1);
    let current = reviewed.revision.to_string();
    assert_eq!(
        form_request(
            &router,
            &delegate,
            "POST",
            &reset,
            &[("company_id", &company), ("expected_revision", &current)]
        )
        .await
        .0,
        StatusCode::SEE_OTHER
    );
    assert_eq!(journey.current(id).await.auth, McpAuth::None);
    assert_eq!(journey.server.counts().calls, 0);
}

#[tokio::test]
async fn gmail_mcp_policy_reviewed_disabled_and_rereview_require_fresh_selection() {
    let journey = Box::pin(Journey::new()).await;
    let (first, account) = journey.reviewed().await;
    let activation = journey.proposal(&first).await;
    let old_version = activation.reviewed_tools[0].version;
    journey
        .confirm(activation.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let active = journey.current(first.id).await;
    let workflow = &journey.env.workflow;
    let args = || {
        json!({
            "connection":{"literal":"mail"},"tool":{"literal":"get_message"},
            "arguments":{"literal":{"messageId":"m1","messageFormat":"PLAIN_TEXT"}},
        })
    };
    let old = admit_fixture(
        workflow,
        &journey.fixture,
        "mcp.call",
        args(),
        Some(first.id),
    )
    .await;
    let stale = admit_fixture(
        workflow,
        &journey.fixture,
        "mcp.call",
        args(),
        Some(first.id),
    )
    .await;
    let f = &journey.fixture;
    let p = journey.env.persistence.pool();
    journey
        .env
        .integration_bindings
        .reset_google(f.owner.id, active.company_id, active.id, active.revision)
        .await
        .unwrap();
    assert!(sqlx::query_scalar::<_, bool>("SELECT revoked_at IS NOT NULL FROM workflow_mcp_operations WHERE company_id=$1 AND connection_id=$2 AND version=$3")
        .bind(active.company_id).bind(active.id).bind(old_version).fetch_one(p).await.unwrap());
    let discover = journey.proposal(&journey.current(active.id).await).await;
    let discovery = journey
        .confirm(discover.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let catalogue = journey
        .env
        .mcp_use_cases
        .refresh_google(f.member.id, journey.owner.clone(), discover.id)
        .await
        .unwrap();
    let reviewed = review_first(&journey, &catalogue).await;
    assert!(
        matches!(&reviewed.auth, McpAuth::Integration(reference) if reference.grant == discovery.id)
    );
    assert!(!reviewed.enabled && reviewed.tool_grants.len() == 1);
    let peer = journey.server.counts();
    assert_failed_worker(&journey, old).await;
    assert_eq!(journey.server.counts(), peer);
    let final_consent = journey.proposal(&reviewed).await;
    assert_ne!(final_consent.reviewed_tools[0].version, old_version);
    journey
        .confirm(final_consent.id, &account, Journey::acceptance())
        .await
        .unwrap();
    assert_failed_worker(&journey, stale).await;
    assert_eq!(journey.server.counts(), peer);
    let fresh = admit_fixture(workflow, f, "mcp.call", args(), Some(active.id)).await;
    drive_fixture(&journey, fresh).await;
    assert_eq!(run_state(&journey, fresh).await, "succeeded");
    assert_eq!(journey.server.counts().calls, peer.calls + 1);
    assert_eq!(journey.token.calls(), 1);
}

async fn run_state(journey: &Journey, run: Uuid) -> String {
    sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
        .bind(journey.fixture.company.id)
        .bind(run)
        .fetch_one(journey.env.persistence.pool())
        .await
        .unwrap()
}

async fn assert_failed_worker(journey: &Journey, run: Uuid) {
    drive_fixture(journey, run).await;
    assert_eq!(run_state(journey, run).await, "failed");
}

#[tokio::test]
async fn gmail_mcp_consent_pages_show_effective_grant_scope_and_reset() {
    for case in ["revoke", "reconnect", "screening"] {
        let journey = Box::pin(Journey::new()).await;
        Box::pin(grant_page_case(&journey, case)).await;
    }
}

async fn grant_page_case(journey: &Journey, case: &str) {
    let (reviewed, account) = journey.reviewed().await;
    let proposal = journey.proposal(&reviewed).await;
    let active = journey
        .confirm(proposal.id, &account, Journey::acceptance())
        .await
        .unwrap();
    let router = consent_router(journey);
    let detail = format!("/ui/profile/vault/{}", account.id.as_uuid());
    let get_page = || form_request(&router, &journey.headers, "GET", &detail, &[]);
    let (status, owner) = get_page().await;
    assert_eq!(status, StatusCode::OK);
    assert!(owner.contains("Revoke tool discovery") && owner.contains("Revoke workflow access"));
    assert!(
        google_setup_fixture(journey, reviewed.id)
            .await
            .contains("Final owner consent recorded")
    );
    let grants = journey
        .env
        .integrations
        .inspect_grants(&journey.owner, account.id, None)
        .await
        .unwrap();
    let discover = grants
        .grants
        .iter()
        .find(|grant| grant.binding.as_str().starts_with("mcp-discovery/"))
        .unwrap();
    let revoke = async |grant: crate::domain::integrations::authority::UseGrant| {
        let path = format!("/ui/profile/vault/grants/{}/revoke", grant.id.as_uuid());
        let (status, _) = form_request(
            &router,
            &journey.headers,
            "POST",
            &path,
            &[("expected_revision", &grant.revision.get().to_string())],
        )
        .await;
        assert_eq!(status, StatusCode::SEE_OTHER);
    };
    revoke(discover.clone()).await;
    let (_, owner) = get_page().await;
    assert!(owner.contains("Revoked") && owner.contains("Revoke workflow access"));
    assert!(
        google_setup_fixture(journey, reviewed.id)
            .await
            .contains("Final owner consent recorded")
    );
    match case {
        "revoke" => revoke(active).await,
        "reconnect" => {
            journey
                .connect_account(BeginConnect {
                    reconnect: Some(ReconnectTarget {
                        account: account.id,
                        authorization: account.authorization_revision,
                    }),
                    ..journey.start(Journey::acceptance())
                })
                .await;
        }
        "screening" => {
            sqlx::query("UPDATE integration_accounts SET screening_acceptance=NULL WHERE id=$1")
                .bind(account.id.as_uuid())
                .execute(journey.env.persistence.pool())
                .await
                .unwrap();
        }
        _ => unreachable!(),
    }
    let (_, owner) = get_page().await;
    if case == "screening" {
        assert!(owner.contains("Fresh owner consent required"));
    } else {
        assert_eq!(owner.matches("— Revoked").count(), 2);
    }
    let manager = google_setup_fixture(journey, reviewed.id).await;
    assert!(manager.contains("Reset setup to request fresh owner consent."));
    assert!(!manager.contains("Final owner consent recorded"));
    assert_eq!(journey.server.counts().calls, 0);
}

#[tokio::test]
async fn gmail_mcp_consent_card_finds_pinned_account_after_first_vault_page() {
    let journey = Box::pin(Journey::new()).await;
    let (reviewed, account) = journey.reviewed().await;
    let proposal = journey.proposal(&reviewed).await;
    let pool = journey.env.persistence.pool();
    let earlier = sqlx::query(
        "INSERT INTO integration_accounts(id,owner_namespace,owner_subject,key,provider_id,auth_config_id,auth_method,credential_schema,status,metadata)
         SELECT lpad(to_hex(n),32,'0')::uuid,owner_namespace,owner_subject,'fixture-unrelated-'||n,
                'static-secret','static-bearer','static_secret','static-v1','disconnected','{\"label\":\"Unrelated private account\"}'
         FROM integration_accounts CROSS JOIN generate_series(1,50) AS n
         WHERE id=$1 AND lpad(to_hex(n),32,'0')::uuid<id",
    ).bind(account.id.as_uuid()).execute(pool).await.unwrap();
    assert_eq!(earlier.rows_affected(), 50);
    let card = park_final_card(&journey, proposal.id).await;
    let router = consent_router(&journey);
    let another_user = owner_headers(&journey, &journey.fixture.owner).await;
    let (denied, page) = form_request(&router, &another_user, "GET", &card.get, &[]).await;
    assert!(matches!(
        denied,
        StatusCode::NOT_FOUND | StatusCode::FORBIDDEN
    ));
    assert!(!page.contains(account.metadata.label()));

    let (status, html) = form_request(&router, &journey.headers, "GET", &card.get, &[]).await;
    assert_eq!(status, StatusCode::OK);
    let revision = format!(
        "{}:{}",
        account.id.as_uuid(),
        account.authorization_revision.get()
    );
    assert!(
        html.contains(&format!("<option value=\"{revision}\">")),
        "pinned account must be selectable"
    );
    assert_eq!(html.matches("<option value=").count(), 1);
    assert!(!html.contains("Unrelated private account"));
    assert!(!html.contains("Start OAuth consent"));
    let (status, _) = send_final_card(&journey, &router, &card, &html, &revision).await;
    assert_eq!(status, StatusCode::OK);
    let state = consent_state(&journey, proposal.id, Some(card.run)).await;
    assert_eq!((state[3].as_i64(), state[4].as_i64()), (Some(1), Some(1)));
}

struct FinalCard {
    get: String,
    run: Uuid,
    correlation: String,
    proposal: Uuid,
}

#[tokio::test]
async fn vault_google_e2e_mcp_review_races_gmail_mcp_consent_g03_timeout_before_custody() {
    let journey = Box::pin(Journey::new()).await;
    let (reviewed, account) = journey.reviewed().await;
    let proposal = journey.proposal(&reviewed).await;
    let card = park_final_card(&journey, proposal.id).await;
    let router = consent_router(&journey);
    let (status, html) = form_request(&router, &journey.headers, "GET", &card.get, &[]).await;
    assert_eq!(status, StatusCode::OK);
    let revision = format!(
        "{}:{}",
        account.id.as_uuid(),
        account.authorization_revision.get()
    );
    let pool = journey.env.persistence.pool();
    let company = journey.fixture.company.id;
    let before = consent_state(&journey, proposal.id, Some(card.run)).await;
    let mut gate = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM users WHERE id=$1 FOR UPDATE")
        .bind(journey.fixture.member.id)
        .fetch_one(&mut *gate)
        .await
        .unwrap();
    let (response, ()) = tokio::join!(
        send_final_card(&journey, &router, &card, &html, &revision),
        async {
            wait_for_fixture_lock(pool, "", "%FROM users WHERE id=ANY%").await;
            let changed = sqlx::query(
                "UPDATE workflow_waits SET created_at=clock_timestamp()-interval '5 seconds',
                 deadline=clock_timestamp()-interval '1 second'
                 WHERE company_id=$1 AND run_id=$2 AND state='waiting'",
            )
            .bind(company)
            .bind(card.run)
            .execute(pool)
            .await
            .unwrap();
            assert_eq!(changed.rows_affected(), 1);
            assert_eq!(
                journey.env.workflow.waits().sweep_waits(8).await.unwrap(),
                1
            );
            gate.rollback().await.unwrap();
        },
    );
    assert!(!response.0.is_success(), "{}", response.1);
    let replay = send_final_card(&journey, &router, &card, &html, &revision).await;
    assert!(!replay.0.is_success(), "{}", replay.1);
    let state: (String, String, Option<String>) = sqlx::query_as(
        "SELECT run.state, wait.state, card.google_confirmation_digest
           FROM workflow_runs AS run JOIN workflow_integration_card_waits AS card
             ON card.company_id=run.company_id AND card.run_id=run.id
           JOIN workflow_waits AS wait ON wait.company_id=card.company_id AND wait.id=card.wait_id
          WHERE run.company_id=$1 AND run.id=$2",
    )
    .bind(company)
    .bind(card.run)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(state, ("failed".into(), "expired".into(), None));
    assert_eq!(
        consent_state(&journey, proposal.id, Some(card.run)).await,
        before
    );
    assert!(!journey.current(reviewed.id).await.enabled);
    assert_eq!(journey.server.counts().calls, 0);
}

async fn park_final_card(journey: &Journey, proposal: Uuid) -> FinalCard {
    let fixture = &journey.fixture;
    let run = admit_fixture(
        &journey.env.workflow,
        fixture,
        "integration.request_connect",
        json!({
            "app":{"literal":APP},"destination":{"literal":GMAIL_MCP_ENDPOINT},
            "proposal_id":{"literal":proposal},"recipient_user_id":{"literal":fixture.member.id},
        }),
        None,
    )
    .await;
    drive_fixture(journey, run).await;
    let correlation: String = sqlx::query_scalar(
        "SELECT correlation FROM workflow_integration_card_waits WHERE company_id=$1 AND run_id=$2",
    )
    .bind(fixture.company.id)
    .bind(run)
    .fetch_one(journey.env.persistence.pool())
    .await
    .unwrap();
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("company_id", &fixture.company.id.to_string())
        .append_pair("app", APP)
        .append_pair("destination", GMAIL_MCP_ENDPOINT)
        .append_pair("run_id", &run.to_string())
        .append_pair("correlation", &correlation)
        .append_pair("proposal_id", &proposal.to_string())
        .finish();
    FinalCard {
        get: format!("/ui/profile/vault/connect?{query}"),
        run,
        correlation,
        proposal,
    }
}

async fn send_final_card(
    journey: &Journey,
    router: &Router,
    card: &FinalCard,
    html: &str,
    revision: &str,
) -> (StatusCode, String) {
    let card_session = html
        .split_once("name=\"card_session\" value=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    assert!(Uuid::parse_str(card_session).is_ok());
    form_request(
        router,
        &journey.headers,
        "POST",
        "/ui/profile/vault/connect/confirm",
        &[
            ("company_id", &journey.fixture.company.id.to_string()),
            ("app", APP),
            ("destination", GMAIL_MCP_ENDPOINT),
            ("run_id", &card.run.to_string()),
            ("correlation", &card.correlation),
            ("proposal_id", &card.proposal.to_string()),
            ("card_session", card_session),
            ("account_revision", revision),
            ("screening_acceptance", &screening::disclosure_digest()),
        ],
    )
    .await
}

#[tokio::test]
async fn gmail_mcp_consent_lost_custody_ack_retires_only_orphan_revision() {
    for from_card in [false, true] {
        let journey = Box::pin(Journey::new()).await;
        Box::pin(settlement_failure_case(
            &journey,
            from_card,
            Fault::DropGrantCommit,
        ))
        .await;
    }
}

#[tokio::test]
async fn gmail_mcp_consent_aborted_custody_commit_leaves_no_grant() {
    for from_card in [false, true] {
        let journey = Box::pin(Journey::new()).await;
        Box::pin(settlement_failure_case(
            &journey,
            from_card,
            Fault::AbortGrantCommit,
        ))
        .await;
    }
}

#[tokio::test]
async fn gmail_mcp_consent_lost_host_rollback_reply_retires_direct_orphan() {
    let journey = Box::pin(Journey::new()).await;
    Box::pin(settlement_failure_case(
        &journey,
        false,
        Fault::DropHostRollback,
    ))
    .await;
}

#[tokio::test]
async fn gmail_mcp_consent_lost_host_rollback_reply_retires_card_orphan() {
    let journey = Box::pin(Journey::new()).await;
    Box::pin(settlement_failure_case(
        &journey,
        true,
        Fault::DropHostRollback,
    ))
    .await;
}

async fn fail_first_host_install(pool: &sqlx::PgPool) {
    sqlx::raw_sql(
        "CREATE SEQUENCE fixture_host_install_attempt;
         CREATE FUNCTION fixture_fail_first_host_install() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
           IF NEW.google_setup_phase='active' AND nextval('fixture_host_install_attempt')=1 THEN
             RAISE EXCEPTION 'fixture refused first host install';
           END IF;
           RETURN NEW;
         END $$;
         CREATE TRIGGER fixture_fail_first_host_install BEFORE UPDATE OF google_setup_phase
         ON company_mcp_connections FOR EACH ROW EXECUTE FUNCTION fixture_fail_first_host_install();",
    ).execute(pool).await.unwrap();
}

async fn settlement_failure_case(journey: &Journey, from_card: bool, fault: Fault) {
    let (reviewed, account) = journey.reviewed().await;
    let proposal = journey.proposal(&reviewed).await;
    let pool = journey.env.persistence.pool();
    let database = if matches!(fault, Fault::DropHostRollback) {
        fail_first_host_install(pool).await;
        ProxyDatabase::Host
    } else {
        ProxyDatabase::Custody
    };
    let proxy = CommitProxy::new(pool, fault).await;
    let bindings = Arc::new(proxy_bindings(journey, &proxy, database).await);
    let router = consent_router_with_bindings(journey, bindings.clone());
    let card = if from_card {
        Some(park_final_card(journey, proposal.id).await)
    } else {
        None
    };
    let html = if let Some(card) = &card {
        let (status, html) = form_request(&router, &journey.headers, "GET", &card.get, &[]).await;
        assert_eq!(status, StatusCode::OK);
        html
    } else {
        String::new()
    };
    let revision = format!(
        "{}:{}",
        account.id.as_uuid(),
        account.authorization_revision.get()
    );
    let proposal_path = format!("/ui/profile/vault/binding-proposals/{}", proposal.id);
    let submit = async || {
        if let Some(card) = &card {
            send_final_card(journey, &router, card, &html, &revision)
                .await
                .0
        } else {
            form_request(
                &router,
                &journey.headers,
                "POST",
                &proposal_path,
                &[
                    ("account_revision", &revision),
                    ("screening_acceptance", &screening::disclosure_digest()),
                ],
            )
            .await
            .0
        }
    };
    assert_eq!(
        submit().await,
        if matches!(fault, Fault::DropHostRollback) {
            StatusCode::INTERNAL_SERVER_ERROR
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        }
    );
    assert_eq!(proxy.dropped(), 1);
    let run = card.as_ref().map(|card| card.run);
    let state = consent_state(journey, proposal.id, run).await;
    assert_eq!(state[0]["consumed"], false);
    assert_eq!((state[3].as_i64(), state[4].as_i64()), (Some(0), Some(0)));
    let current = journey.current(reviewed.id).await;
    assert!(
        !current.enabled && current.auth == reviewed.auth && current.revision == reviewed.revision
    );
    let business = format!("mcp/{}/{}", reviewed.company_id, reviewed.id);
    let binding = async || {
        journey
            .env
            .integrations
            .inspect_grants(&journey.owner, account.id, None)
            .await
            .unwrap()
            .grants
            .into_iter()
            .find(|grant| grant.binding.as_str() == business)
    };
    let orphan = binding().await;
    let committed = !matches!(fault, Fault::AbortGrantCommit);
    if committed {
        let grant = orphan
            .as_ref()
            .expect("committed candidate must survive as a revoked row");
        assert!(!grant.enabled, "the committed orphan must be revoked");
        assert_eq!(grant.revision.get(), 2);
    } else {
        assert!(orphan.is_none(), "the aborted candidate must not exist");
    }

    assert_eq!(
        submit().await,
        if from_card {
            StatusCode::OK
        } else {
            StatusCode::SEE_OTHER
        }
    );
    let active = binding().await.unwrap();
    assert!(active.enabled);
    if let Some(mut stale) = orphan {
        assert_eq!(active.id, stale.id);
        assert_eq!(active.revision.get(), 3);
        stale.revision = GrantRevision::new(1).unwrap();
        stale.enabled = true;
        bindings
            .vault
            .revoke_confirmed_candidate(&stale)
            .await
            .unwrap();
        assert_eq!(binding().await, Some(active));
    } else {
        assert_eq!(active.revision.get(), 1);
    }
    let state = consent_state(journey, proposal.id, run).await;
    assert_eq!(state[0]["consumed"], true);
    assert_eq!(
        (state[3].as_i64(), state[4].as_i64()),
        if from_card {
            (Some(1), Some(1))
        } else {
            (Some(0), Some(0))
        }
    );
    assert!(journey.current(reviewed.id).await.enabled);
    assert_eq!(journey.server.counts().calls, 0);
}

const RESERVED_HTTP_ORIGINS: [&str; 4] = [
    "https://gmailmcp.googleapis.com",
    "https://CALENDARMCP.GOOGLEAPIS.COM.:8443/",
    "https://calendarmcp.googleapis.com",
    "https://GMAILMCP.GOOGLEAPIS.COM.:8443/",
];
const GENERIC_HTTP_ORIGIN: &str = "https://api.widget.example";

#[tokio::test]
async fn vault_google_e2e_mcp_retired_http_binding_is_unavailable() {
    use crate::{
        application::workflow::http::{HttpConnectionWrite, HttpOrigin},
        domain::entities::value_objects::HttpConnectionSlug,
    };
    let journey = Box::pin(Journey::new()).await;
    let company = journey.fixture.company.id;
    let owner = journey.fixture.owner.id;
    let connection = journey
        .env
        .workflow
        .http_connections()
        .create_http(
            CompanyId::new(company),
            WorkflowActor::authenticated(owner).unwrap(),
            None,
            HttpConnectionWrite {
                slug: HttpConnectionSlug::parse("retired-app-probe").unwrap(),
                origin: HttpOrigin::parse("https://gmail.googleapis.com").unwrap(),
                bearer: false,
            },
        )
        .await
        .unwrap();
    let router = consent_router(&journey);
    let headers = owner_headers(&journey, &journey.fixture.owner).await;
    for (app, expected) in [
        ("gmail-read_only", StatusCode::SERVICE_UNAVAILABLE),
        ("gmail-send_and_write", StatusCode::SERVICE_UNAVAILABLE),
        ("static-bearer", StatusCode::SEE_OTHER),
    ] {
        let (status, _) = form_request(
            &router,
            &headers,
            "POST",
            "/ui/profile/vault/binding-proposals",
            &[
                ("company", &company.to_string()),
                ("connection", &connection.id.to_string()),
                ("kind", "http"),
                ("app", app),
                ("expected_revision", &connection.revision.to_string()),
            ],
        )
        .await;
        assert_eq!(status, expected, "{app}");
    }
    let proposals: Vec<String> = sqlx::query_scalar(
        "SELECT app_id FROM integration_binding_proposals WHERE company_id=$1 AND connection_id=$2",
    )
    .bind(company)
    .bind(connection.id)
    .fetch_all(journey.env.persistence.pool())
    .await
    .unwrap();
    assert_eq!(proposals, ["static-bearer"]);
    assert_eq!(journey.token.calls(), 0);
    assert_eq!(journey.server.counts().calls, 0);
}

#[tokio::test]
async fn gmail_mcp_policy_reserved_hosts_refuse_http_configuration_and_specs() {
    let journey = Arc::new(Journey::new().await);
    let router = generic_configuration_router(journey.clone());
    let headers = owner_headers(&journey, &journey.fixture.owner).await;
    let company = journey.fixture.company.id;
    let pool = journey.env.persistence.pool();
    let counts = async || {
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT (SELECT count(*) FROM workflow_http_connections WHERE company_id=$1),
                (SELECT count(*) FROM workflow_http_operations WHERE company_id=$1)",
        )
        .bind(company)
        .fetch_one(pool)
        .await
        .unwrap()
    };
    let before = counts().await;
    let mut outcomes = Vec::new();
    for (n, origin) in RESERVED_HTTP_ORIGINS.into_iter().enumerate() {
        outcomes.push(submit_http_configuration(&router, &headers, company, n, origin).await);
    }
    let denied_counts = counts().await;
    let controls =
        submit_http_configuration(&router, &headers, company, 4, GENERIC_HTTP_ORIGIN).await;
    assert_eq!(
        controls,
        [StatusCode::SEE_OTHER, StatusCode::OK, StatusCode::SEE_OTHER]
    );
    assert_eq!(
        outcomes,
        vec![
            [
                StatusCode::BAD_REQUEST,
                StatusCode::UNPROCESSABLE_ENTITY,
                StatusCode::BAD_REQUEST
            ];
            4
        ]
    );
    assert_eq!(denied_counts, before);
    assert_eq!(counts().await, (before.0 + 3, before.1 + 1));
}

fn generic_configuration_router(journey: Arc<Journey>) -> Router {
    use crate::adapters::http::{auth, routes::connection_levels, security};
    let sessions = Arc::new(SessionAuthority::new(
        &journey.env.config,
        journey.env.persistence.clone(),
    ));
    let configuration = Router::new()
        .route(
            "/ui/integrations/spec/commit",
            post(
                |State(journey): State<Arc<Journey>>,
                 user: AuthenticatedUser,
                 form: Form<SpecCommitForm>| async move {
                    spec_commit(journey.env.workspace(&journey.fixture, user.id), form).await
                },
            ),
        )
        .route(
            "/ui/integrations/static-connect",
            post(
                |State(journey): State<Arc<Journey>>,
                 user: AuthenticatedUser,
                 form: Form<StaticConnectForm>| async move {
                    static_connect(journey.env.workspace(&journey.fixture, user.id), form).await
                },
            ),
        )
        .with_state(journey.clone());
    connection_levels::router::<connection_levels::ConnectionServices>()
        .with_state(connection_levels::ConnectionServices {
            workflow: journey.env.workflow.clone(),
            mcp_use_cases: journey.env.mcp_use_cases.clone(),
        })
        .merge(configuration)
        .layer(axum::middleware::from_fn_with_state(
            sessions,
            auth::require_auth,
        ))
        .layer(axum::middleware::from_fn_with_state(
            journey.env.config.clone(),
            security::browser_security,
        ))
}

async fn submit_http_configuration(
    router: &Router,
    headers: &HeaderMap,
    company: Uuid,
    n: usize,
    origin: &str,
) -> [StatusCode; 3] {
    let manual = form_request(
        router,
        headers,
        "POST",
        &format!("/ui/companies/{company}/http-connections"),
        &[("slug", &format!("fixture-manual-{n}")), ("origin", origin)],
    )
    .await
    .0;
    let mut request = Request::post(format!("/api/companies/{company}/http-connections"))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::HOST, "localhost")
        .header(header::ORIGIN, "http://localhost")
        .body(Body::from(
            json!({"slug":format!("fixture-json-{n}"),"origin":origin}).to_string(),
        ))
        .unwrap();
    request.headers_mut().extend(headers.clone());
    let json_status = router.clone().oneshot(request).await.unwrap().status();
    let spec_text = format!(
        "openapi: 3.0.0\ninfo: {{title: Widgets, version: 1.0.0}}\nservers: [{{url: '{origin}'}}]\npaths:\n  /widgets:\n    get:\n      operationId: list_widgets\n      responses:\n        '200': {{description: OK}}\n"
    );
    let digest = format!("{:x}", Sha256::digest(spec_text.as_bytes()));
    let spec = form_request(
        router,
        headers,
        "POST",
        "/ui/integrations/spec/commit",
        &[
            ("company_id", &company.to_string()),
            ("new_connection_slug", &format!("fixture-spec-{n}")),
            ("approved_origin", origin),
            ("format", "openapi"),
            ("spec_text", &spec_text),
            ("spec_digest", &digest),
            ("selected_slugs", "list_widgets"),
        ],
    )
    .await
    .0;
    [manual, json_status, spec]
}

#[tokio::test]
async fn gmail_mcp_policy_reserved_hosts_refuse_both_static_posts() {
    let journey = Arc::new(Journey::new().await);
    let catalog = generic_configuration_router(journey.clone());
    let cards = consent_router(&journey);
    let company = journey.fixture.company.id.to_string();
    let pool = journey.env.persistence.pool();
    let stored = async || {
        sqlx::query_as::<_, (String, i64)>(
            "SELECT key,revision FROM integration_accounts WHERE owner_subject=$1 ORDER BY key",
        )
        .bind(journey.fixture.member.id.to_string())
        .fetch_all(pool)
        .await
        .unwrap()
    };
    let static_post = async |router: &Router, path: &str, origin: &str, key: &str| {
        form_request(
            router,
            &journey.headers,
            "POST",
            path,
            &[
                ("company_id", &company),
                ("app", "static-bearer"),
                ("destination", origin),
                ("key", key),
                ("label", "Fixture static"),
                ("value", "local-fixture-value"),
            ],
        )
        .await
        .0
    };
    let catalog_path = "/ui/integrations/static-connect";
    let card_path = "/ui/profile/vault/request-secret";
    assert_eq!(
        static_post(
            &catalog,
            catalog_path,
            GENERIC_HTTP_ORIGIN,
            "catalog-control"
        )
        .await,
        StatusCode::SEE_OTHER
    );
    assert!(
        static_post(&cards, card_path, GENERIC_HTTP_ORIGIN, "card-control")
            .await
            .is_success()
    );
    let before = stored().await;
    assert_eq!(before.len(), 2);
    let mut outcomes = Vec::new();
    for origin in RESERVED_HTTP_ORIGINS {
        outcomes.push(static_post(&catalog, catalog_path, origin, "reserved-catalog").await);
        outcomes.push(static_post(&cards, card_path, origin, "card-control").await);
    }
    let after = stored().await;
    assert_eq!(outcomes, vec![StatusCode::FORBIDDEN; 8]);
    assert_eq!(after, before);
}
