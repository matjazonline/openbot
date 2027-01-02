use super::*;
use crate::application::workflow::meta_financial::NativeAuthority;
use std::sync::atomic::{AtomicUsize, Ordering};

struct ProtectedReader {
    fixture: Fixture,
    run: RunId,
    financial: Uuid,
    lane: crate::entities::mcp::CompanyMcpConnection,
    token: SecretString,
    calls: Arc<AtomicUsize>,
    client: Arc<HttpMcpClient>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for ProtectedReader {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl ProtectedReader {
    async fn new() -> Self {
        let mut fixture = Fixture::new().await;
        fixture.persistence = PostgresPersistence::with_credential_cipher(
            fixture.persistence.pool().clone(),
            CredentialCipher::for_test(),
        )
        .with_app_domain("agents.test");
        let owner = fixture.target;
        let (company, actor, workflow) = (owner.company, owner.actor, owner.workflow);
        let native = NativeAuthority {
            peer: Uuid::new_v4(),
            company: Uuid::new_v4(),
            unit: Uuid::new_v4(),
            shop: Uuid::new_v4(),
            store: Uuid::new_v4(),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let path = format!(
            "/api/marketing/v1/stores/{}/meta/workflow/audience",
            native.store
        );
        let endpoint = format!("{origin}{path}");
        let (enrollment, installation) = (Uuid::new_v4(), Uuid::new_v4());
        let token = SecretString::from("r51-local-current-audience".to_owned());
        let calls = Arc::new(AtomicUsize::new(0));
        let route = local_audience(
            native.clone(),
            company,
            actor,
            enrollment,
            installation,
            calls.clone(),
        );
        let app = axum::Router::new().route(&path, route);
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let p = &fixture.persistence;
        let client = Arc::new(HttpMcpClient::new(
            EndpointPolicy::new([endpoint.clone()]).unwrap(),
        ));
        p.set_meta_financial_client(client.clone()).unwrap();
        let lane = configure_peer(
            p,
            company.as_uuid(),
            "workflow-audience",
            &endpoint,
            token.clone(),
        )
        .await;
        let shop = configure_peer(
            p,
            company.as_uuid(),
            "shop",
            &format!("{origin}/mcp/shop"),
            SecretString::from("r51-local-shop".to_owned()),
        )
        .await;
        let marketing = configure_peer(
            p,
            company.as_uuid(),
            "marketing",
            &format!("{origin}/mcp/marketing"),
            SecretString::from("r51-local-marketing".to_owned()),
        )
        .await;
        let source = serde_json::from_str(&registry::example("data.map").unwrap().source).unwrap();
        let version = fixture.publish_workflow(workflow, source).await;
        let binding = BindingTarget {
            company,
            actor,
            binding: WorkflowBindingId::new(Uuid::new_v4()),
        };
        let pin = |connection: &crate::entities::mcp::CompanyMcpConnection| {
            json!({
                "connection": connection.id, "revision": connection.revision,
                "credential_revision": connection.credential_revision,
            })
        };
        let member = json!({"id": enrollment, "member": actor.user_id()});
        let params = json!({"meta_financial_scope": {
            "installation": installation, "connection": lane.id, "native": native, "site": Uuid::new_v4(),
            "sources": {"shop": pin(&shop), "marketing": pin(&marketing)},
            "audience": {"actor": member, "readers": [member], "shop_credential": Uuid::new_v4()},
        }});
        let service = BindingService::new(Preflight, p.clone(), p.clone(), p.clone());
        a3_activate_binding(
            &service,
            binding,
            version,
            params,
            BTreeMap::new(),
            Some(actor),
        )
        .await;
        let run = admitted(p, company, actor, binding.binding).await;
        let financial = sqlx::query_scalar(
            "SELECT meta_financial_scope FROM workflow_runs WHERE (company_id,id)=($1,$2)",
        )
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
        Self {
            fixture,
            run,
            financial,
            lane,
            token,
            calls,
            client,
            server,
        }
    }

    fn p(&self) -> &PostgresPersistence {
        &self.fixture.persistence
    }

    async fn reader(&self) -> Uuid {
        let company = self.fixture.target.company;
        let viewer = self.fixture.target.actor.user_id();
        super::super::super::meta_financial::guard_run(
            self.p(),
            company,
            self.run,
            Some(viewer),
            None,
        )
        .await
        .unwrap()
        .expect("actual guarded viewer gets current native scope")
    }

    async fn snapshot(&self) -> Value {
        sqlx::query_scalar("SELECT jsonb_build_object(
            'debits', (SELECT coalesce(jsonb_agg(d.id ORDER BY d.id),'[]') FROM workflow_mcp_review_debits d
                WHERE (d.discovery_company_id,d.discovery_connection_id)=($1,$3) AND d.closed_at IS NOT NULL
                  AND d.retain_until>statement_timestamp()),
            'owners', (SELECT count(*) FROM workflow_mcp_review_tickets WHERE (company_id,run_id)=($1,$2)),
            'attempts', (SELECT count(*) FROM task_attempts a JOIN background_tasks b ON b.id=a.task_id
                JOIN workflow_executions e ON (e.company_id,e.id)=(b.company_id,b.workflow_execution_id)
                WHERE (e.company_id,e.run_id)=($1,$2)),
            'effects', (SELECT count(*) FROM workflow_action_remote_entries WHERE (company_id,run_id)=($1,$2)),
            'revision', (SELECT revision FROM workflow_runs WHERE (company_id,id)=($1,$2)))")
            .bind(self.fixture.target.company.as_uuid()).bind(self.run.as_uuid()).bind(self.lane.id)
            .fetch_one(self.p().pool()).await.unwrap()
    }
}

async fn admitted(
    p: &PostgresPersistence,
    company: CompanyId,
    actor: WorkflowActor,
    binding: WorkflowBindingId,
) -> RunId {
    use crate::application::workflow::manual::{StartRun, start};
    let service = WorkflowService::new(
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
    );
    start(
        &service,
        StartRun {
            selection: None,
            expected_binding_revision: None,
            company_id: company,
            actor,
            binding_id: binding,
            association: RelatedAssociation::Company,
            input: json!({}),
            idempotency_key: "r51-local-scope".to_owned(),
            rerun_of: None,
            history_session: None,
        },
    )
    .await
    .unwrap()
    .run
}

fn local_audience(
    native: NativeAuthority,
    company: CompanyId,
    actor: WorkflowActor,
    enrollment: Uuid,
    installation: Uuid,
    calls: Arc<AtomicUsize>,
) -> axum::routing::MethodRouter {
    axum::routing::post(
        move |headers: axum::http::HeaderMap, axum::Json(body): axum::Json<Value>| async move {
            let member = json!({"id": enrollment, "member": actor.user_id()});
            assert_eq!(
                headers.get("Authorization").unwrap(),
                "Bearer r51-local-current-audience"
            );
            assert_eq!(body["company"], json!(company.as_uuid()));
            assert_eq!(body["installation"], json!(installation));
            assert_eq!(body["audience"]["actor"], member);
            if !body["viewer"].is_null() {
                assert_eq!(body["viewer"], member);
            }
            calls.fetch_add(1, Ordering::SeqCst);
            axum::Json(native)
        },
    )
}

#[tokio::test]
async fn meta_a3_r51_active_observer_refuses_a_real_surplus_paid_current_guard() {
    use super::super::super::{meta_r51_observation as proof, meta_r51_route::Lane};
    let live = Box::pin(ProtectedReader::new()).await;
    let first = live.snapshot().await;
    let before = live.calls.load(Ordering::SeqCst);
    let start = Instant::now();
    let (observed, failure) = proof::control_extra_guard(async {
        proof::register_lane(Lane::Audience, &live.lane, &live.token);
        proof::set_actor(live.fixture.target.actor.user_id());
        proof::set_run(live.run.as_uuid(), live.financial);
        assert_eq!(live.reader().await, live.financial);
        assert_eq!(live.reader().await, live.financial);
        live.snapshot().await
    })
    .await;
    assert!(start.elapsed() < Duration::from_secs(25));
    assert!(failure.unwrap().contains("unassigned paid discovery group"));
    assert_eq!(live.calls.load(Ordering::SeqCst) - before, 2);
    let retained = observed["debits"].as_array().unwrap();
    assert_eq!(
        retained.len(),
        first["debits"].as_array().unwrap().len() + 2
    );
    assert!(retained.len() < 10);
    assert_eq!(first["effects"], observed["effects"]);
    assert_eq!(first["revision"], observed["revision"]);
}

#[tokio::test]
async fn meta_a3_r51_real_scoped_discovery_timeout_retries_only_the_same_read() {
    let live = Box::pin(ProtectedReader::new()).await;
    let original = live.snapshot().await;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(live.p().pool().connect_options().as_ref().clone())
        .await
        .unwrap();
    let reader = PostgresPersistence::new(pool.clone());
    let before = reader.poll_work(None, 128).await.unwrap();
    assert!(
        before
            .candidates
            .iter()
            .any(|candidate| candidate.scope.run == live.run)
    );
    let held = pool.acquire().await.unwrap();
    let began = Instant::now();
    assert!(
        matches!(reader.poll_work(None, 128).await, Err(AppError::Conflict(reason)) if reason == READ_TIMEOUT)
    );
    assert!(began.elapsed() >= Duration::from_secs(2));
    assert_eq!(original, live.snapshot().await);
    let mut recovery = ScopedDiscovery::default();
    let original_alarm = began + Duration::from_secs(25);
    let fresh = recovery
        .fresh_read(original_alarm, async { drop(held) }, || {
            reader.poll_work(None, 128)
        })
        .await
        .unwrap();
    assert_eq!(before.next, fresh.next);
    let scope = |page: PollPage| {
        page.candidates
            .into_iter()
            .map(|candidate| (candidate.scope, candidate.work))
            .collect::<Vec<_>>()
    };
    assert_eq!(scope(before), scope(fresh));
    assert!(
        recovery
            .fresh_read(
                original_alarm,
                async { panic!("a repeated fault cannot prepare another retry") },
                || reader.poll_work(None, 128)
            )
            .await
            .is_err()
    );
    let held_again = pool.acquire().await.unwrap();
    let mut repeated = ScopedDiscovery::default();
    assert!(
        matches!(repeated.fresh_read(original_alarm, std::future::ready(()), || reader.poll_work(None, 128)).await, Err(AppError::Conflict(reason)) if reason == READ_TIMEOUT)
    );
    drop(held_again);
    let mut late = ScopedDiscovery::default();
    assert!(
        late.fresh_read(
            Instant::now(),
            async { panic!("expired active alarm cannot prepare another retry") },
            || reader.poll_work(None, 128)
        )
        .await
        .is_err()
    );
    assert_eq!(original, live.snapshot().await);
    pool.close().await;
}

#[path = "meta_a3_continuation_fair_control.rs"]
mod fair;

impl ProtectedReader {
    fn scope(&self) -> crate::application::workflow::run_views::RunReadScope {
        crate::application::workflow::run_views::RunReadScope {
            company: self.fixture.target.company,
            run: self.run,
            viewer: self.fixture.target.actor,
        }
    }

    async fn saved_execution(&self) -> Uuid {
        let scope = self.scope();
        sqlx::query_scalar("SELECT id FROM workflow_executions WHERE (company_id,run_id)=($1,$2)")
            .bind(scope.company.as_uuid())
            .bind(scope.run.as_uuid())
            .fetch_one(self.p().pool())
            .await
            .unwrap()
    }

    async fn current_lane_debits(&self) -> Vec<Uuid> {
        use crate::application::workflow::mcp::ReviewSessionIdentity;
        let identity = ReviewSessionIdentity::for_bearer(self.lane.endpoint.clone(), &self.token);
        sqlx::query_scalar(
            "SELECT id FROM workflow_mcp_review_debits
             WHERE (endpoint,credential)=($1,$2) AND retain_until>clock_timestamp()
             ORDER BY id",
        )
        .bind(identity.endpoint.as_str())
        .bind(identity.credential.as_slice())
        .fetch_all(self.p().pool())
        .await
        .unwrap()
    }

    async fn wait_for_debits(&self, deadline: Instant, count: usize) -> Vec<Uuid> {
        a3_receive_by(deadline, async {
            loop {
                let debits = self.current_lane_debits().await;
                if debits.len() <= count {
                    return debits;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("exact same-pin debits must reach the observed release frontier")
    }

    async fn fill_staggered_history_lane(&self) -> Instant {
        // Drain the fixture's actual admission debits before starting this independent pressure case.
        self.wait_for_debits(Instant::now() + Duration::from_secs(75), 0)
            .await;
        let deadline = Instant::now() + Duration::from_secs(75);
        assert_eq!(self.reader().await, self.financial);
        tokio::time::sleep(Duration::from_secs(3)).await;
        for _ in 0..9 {
            assert_eq!(self.reader().await, self.financial);
        }
        assert_eq!(self.current_lane_debits().await.len(), 10);
        deadline
    }

    fn engine(&self) -> Arc<crate::infra::workflow::WorkflowServices> {
        crate::infra::workflow::WorkflowEngine::for_tests_with_mcp(
            self.p().clone(),
            self.client.clone(),
        )
        .services()
    }
}

#[tokio::test]
async fn meta_a3_r53_direct_history_spends_the_single_returned_seat_before_deferral() {
    use crate::application::workflow::{
        agent_history_views::HistoryPageRequest, run_views::RunViews,
    };

    let live = Box::pin(ProtectedReader::new()).await;
    let scope = live.scope();
    let execution = live.saved_execution().await;
    Box::pin(super::super::reserved_views::assert_empty_history(
        live.p(),
        scope,
        execution,
    ))
    .await;
    let deadline = Box::pin(live.fill_staggered_history_lane()).await;
    let before = live.wait_for_debits(deadline, 9).await;
    assert_eq!(before.len(), 9);
    let initial_calls = live.calls.load(Ordering::SeqCst);
    let page = HistoryPageRequest::new(None, None).unwrap();
    let read = a3_receive_by(
        deadline,
        live.p().agent_history_page(scope, execution, page),
    )
    .await
    .unwrap();
    assert!(matches!(read, Err(AppError::McpPreparationDeferred(_))));
    assert_eq!(live.calls.load(Ordering::SeqCst) - initial_calls, 1);
    let after = live.current_lane_debits().await;
    assert_eq!(after.len(), 10);
    assert!(before.iter().all(|debit| after.contains(debit)));
    let added = after
        .into_iter()
        .find(|debit| !before.contains(debit))
        .unwrap();
    let closed: bool = sqlx::query_scalar(
        "SELECT closed_at IS NOT NULL AND origin_turn IS NULL
         FROM workflow_mcp_review_debits WHERE id = $1 AND discovery_company_id = $2
           AND discovery_connection_id = $3",
    )
    .bind(added)
    .bind(scope.company.as_uuid())
    .bind(live.lane.id)
    .fetch_one(live.p().pool())
    .await
    .unwrap();
    assert!(closed);
    eprintln!(
        "R53 direct exact history charged and closed only Before on one actual returned seat"
    );
}

#[tokio::test]
async fn meta_a3_r53_json_history_reserves_both_seats_before_either_charge() {
    use super::super::super::{
        meta_financial_http::Purpose, meta_r49_observation as trace, meta_r51_observation as paid,
        meta_r51_route::Lane,
    };
    use super::super::reserved_views;
    use crate::application::session::{SessionId, VerifiedSession};

    let live = Box::pin(ProtectedReader::new()).await;
    let scope = live.scope();
    let execution = live.saved_execution().await;
    Box::pin(reserved_views::assert_empty_history(
        live.p(),
        scope,
        execution,
    ))
    .await;
    let router =
        crate::adapters::http::routes::workflows::reconciliation_test_router(live.engine());
    let path = format!(
        "/api/companies/{}/workflow-runs/{}/steps/{execution}/history",
        scope.company.as_uuid(),
        scope.run.as_uuid()
    );
    let session = VerifiedSession {
        user_id: scope.viewer.user_id(),
        session_id: SessionId(Uuid::new_v4()),
    };
    Box::pin(a3_keep_run_fence(live.p())).await;
    let deadline = Box::pin(live.fill_staggered_history_lane()).await;
    paid::install_reservation_proof(live.p()).await;
    let before = live.wait_for_debits(deadline, 9).await;
    assert_eq!(before.len(), 9);
    let initial_calls = live.calls.load(Ordering::SeqCst);
    let invocation = Uuid::new_v4();
    Box::pin(paid::control_named_history(async {
        paid::register_lane(Lane::Audience, &live.lane, &live.token);
        paid::set_actor(scope.viewer.user_id());
        paid::set_run(scope.run.as_uuid(), live.financial);
        paid::begin_named_view(
            scope.run.as_uuid(),
            scope.viewer.user_id(),
            Purpose::HistoryBefore,
            invocation,
        );

        let deferred = a3_receive_by(
            deadline,
            trace::invoke(
                invocation,
                reserved_views::get_once(&router, session, &path),
            ),
        )
        .await
        .unwrap();
        reserved_views::capacity_delay(deferred).await;
        assert_eq!(live.calls.load(Ordering::SeqCst), initial_calls);
        assert_eq!(live.current_lane_debits().await, before);
        let pending: (i64, i32, i64, i64) = sqlx::query_as(
            "SELECT count(DISTINCT r.id), coalesce(max(k.demand), 0)::int,
                    count(u.charged_debit), count(r.generation)
             FROM workflow_mcp_protected_requests r
             JOIN workflow_mcp_protected_request_keys k
               ON (k.company_id,k.request_id)=(r.company_id,r.id)
             JOIN workflow_mcp_protected_request_uses u
               ON (u.company_id,u.request_id)=(r.company_id,r.id)
             WHERE r.company_id=$1 AND r.viewer_id=$2 AND u.scope_id=$3",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.viewer.user_id())
        .bind(live.financial)
        .fetch_one(live.p().pool())
        .await
        .unwrap();
        assert_eq!(pending, (1, 2, 0, 0));
        let queued: Uuid = sqlx::query_scalar(
            "SELECT id FROM workflow_mcp_protected_requests
             WHERE company_id=$1 AND viewer_id=$2 AND generation IS NULL",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.viewer.user_id())
        .fetch_one(live.p().pool())
        .await
        .unwrap();
        assert!(live.wait_for_debits(deadline, 8).await.len() <= 8);
        let response = a3_receive_by(
            deadline,
            trace::invoke(
                invocation,
                reserved_views::get_once(&router, session, &path),
            ),
        )
        .await
        .unwrap();
        reserved_views::assert_empty_response(response).await;
        paid::finish_named_view(Purpose::HistoryBefore, invocation);
        paid::seal_reservations(live.p()).await;
        let granted: (i64, i64) = sqlx::query_as(
            "SELECT count(*), count(generation)
             FROM a3_observed_mcp_request_use WHERE company=$1 AND request=$2",
        )
        .bind(scope.company.as_uuid())
        .bind(queued)
        .fetch_one(live.p().pool())
        .await
        .unwrap();
        assert_eq!(
            granted,
            (2, 2),
            "the identical queued owner obtained the pair"
        );
        assert_eq!(live.calls.load(Ordering::SeqCst) - initial_calls, 2);
    }))
    .await;
    eprintln!("R53 JSON history deferred at one seat, then used and finished its exact named pair");
}

#[tokio::test]
async fn meta_a3_r53_composed_html_step_and_history_keep_their_shipped_scope() {
    use axum::http::{Method, StatusCode};
    for history in [false, true] {
        let live = Box::pin(ProtectedReader::new()).await;
        let scope = live.scope();
        let execution = live.saved_execution().await;
        let engine = live.engine();
        let router = crate::adapters::http::routes::workflows::fixture_browser_routes(
            Arc::new(live.p().clone()),
            engine,
        );
        let suffix = if history { "/history" } else { "" };
        let path = format!(
            "/ui/workflow-runs/{}/steps/{execution}{suffix}?company_id={}",
            scope.run.as_uuid(),
            scope.company.as_uuid(),
        );
        let initial_calls = live.calls.load(Ordering::SeqCst);
        let response = Box::pin(a3_workflow_http(
            &router,
            Method::GET,
            &path,
            scope.viewer.user_id(),
            "",
            "application/json",
        ))
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 512 * 1024)
            .await
            .unwrap();
        if history {
            assert!(
                String::from_utf8_lossy(&body)
                    .contains("This step has no recorded agent exchange.")
            );
        } else {
            assert!(!body.is_empty());
        }
        assert_eq!(
            live.calls.load(Ordering::SeqCst) - initial_calls,
            if history { 6 } else { 4 }
        );
    }
}
