//! The decision page and API over a decision the production engine parks.
use super::*;

/// A business decision `owner` reviews, routed `accept`/`revise` to a final map.
fn decision_source(workflow: Uuid, reviewer: Uuid) -> Value {
    let mut source = example("decision.human", workflow);
    let start = &mut source["steps"]["start"];
    start["with"]["reviewers"] = json!({"literal": [{"kind": "principal", "id": reviewer}]});
    start["with"]["deadline"] =
        json!({"literal": (chrono::Utc::now() + chrono::Duration::minutes(20)).to_rfc3339()});
    start["with"]["data_schema"] = json!({"literal": {"type": "string", "maxLength": 32}});
    start["routes"]["choices"] = json!({"accept": "finish", "revise": "finish"});
    source["steps"]["finish"] = json!({"type": "data.map", "with": {"value": {"literal": 1},
        "output_schema": {"literal": {"type": "integer"}}}, "routes": {"success": "$end"}});
    source
}

/// A reviewer is a person principal, not an account: the owner's.
async fn owner_principal(f: &Fixture) -> Uuid {
    sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id=$1 AND user_id=$2 AND kind='person'",
    )
    .bind(f.company)
    .bind(f.owner)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap()
}

/// The decision a review notice links to, through the production engine: the page and the API
/// show the decision's own choices; comments and the submission replay by key; a stale revision
/// is a conflict; a stranger is refused everywhere; the submission continues the run.
#[tokio::test]
async fn decision_routes_and_page_drive_a_parked_decision() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let reviewer = owner_principal(&f).await;
    let (_, version) = f
        .published(
            f.owner,
            f.company,
            decision_source(Uuid::new_v4(), reviewer),
        )
        .await;
    let binding = f.bound(f.owner, f.company, version).await;
    let (status, started) = f
        .start(f.owner, f.company, binding, "review", json!({}))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{started}");
    let run = uuid(&started["run_id"]);
    let decision_of = async || -> Option<Uuid> {
        sqlx::query_scalar("SELECT id FROM workflow_decisions WHERE run_id = $1")
            .bind(run)
            .fetch_optional(f.persistence.pool())
            .await
            .unwrap()
    };
    f.run_until("the decision parks", async || decision_of().await.is_some())
        .await;
    let decision = decision_of().await.unwrap();

    let (status, page) =
        answer(decisions::page(f.state(), by(f.owner), Path(decision)).await).await;
    assert_eq!(status, StatusCode::OK);
    let page = page.as_str().unwrap().to_owned();
    for expected in [r#"value="accept""#, r#"value="revise""#, "hx-disabled-elt"] {
        assert!(page.contains(expected), "the page lacks {expected}");
    }
    let (status, view) =
        answer(decisions::read(f.state(), by(f.owner), Path((f.company, decision))).await).await;
    assert_eq!(status, StatusCode::OK, "{view}");
    assert_eq!(view["choices"], json!(["accept", "revise"]), "{view}");

    let comment = |key: &str| {
        decisions::comment(
            f.state(),
            by(f.owner),
            Path((f.company, decision)),
            body(json!({"command_key": key, "body": "Looks right"})),
        )
    };
    let (status, posted) = answer(comment("n1").await).await;
    assert_eq!(
        (status, posted["replayed"].clone()),
        (StatusCode::CREATED, json!(false))
    );
    let (status, posted) = answer(comment("n1").await).await;
    assert_eq!(
        (status, posted["replayed"].clone()),
        (StatusCode::OK, json!(true))
    );
    let (status, section) = answer(
        decisions::ui_comment(
            f.state(),
            by(f.owner),
            Path(decision),
            Form(decisions::CommentForm {
                command_key: "n2".into(),
                body: "Second <look>".into(),
            }),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let section = section.as_str().unwrap();
    assert!(section.contains("Comment posted") && section.contains("Second &lt;look&gt;"));

    let ui_submit = |user: Uuid, key: &str, data: &str| {
        decisions::ui_submit(
            f.state(),
            by(user),
            Path(decision),
            axum::body::Bytes::from(
                url::form_urlencoded::Serializer::new(String::new())
                    .extend_pairs([
                        ("command_key", key.to_owned()),
                        (
                            "expected_revision",
                            view["revision"].as_i64().unwrap().to_string(),
                        ),
                        (
                            "expected_artifact",
                            view["artifact_digest"].as_str().unwrap().to_owned(),
                        ),
                        ("choice", "accept".into()),
                        ("feedback", String::new()),
                        ("data_mode", "json".into()),
                        ("data", data.to_owned()),
                    ])
                    .finish(),
            ),
        )
    };
    let (status, refused) = answer(ui_submit(f.owner, "s0", "{not json").await).await;
    assert_eq!(status, StatusCode::OK);
    assert!(refused.as_str().unwrap().contains("not valid JSON"));

    let submit = |user: Uuid, company: Uuid, key: &str, revision: i64, choice: &str| {
        decisions::submit(
            f.state(),
            by(user),
            Path((company, decision)),
            body(json!({"command_key": key, "expected_revision": revision,
                "expected_artifact": view["artifact_digest"], "choice": choice, "data": "ok"})),
        )
    };
    let revision = view["revision"].as_i64().unwrap();
    assert_eq!(
        answer(submit(f.owner, f.company, "s1", revision + 1, "accept").await)
            .await
            .0,
        StatusCode::CONFLICT
    );
    // F058: every decision route against another tenant's decision, and a member who is not a
    // reviewer. The UI forms turn a refusal into a banner first; the follow-up read refuses too.
    let comment_as = |user: Uuid, company: Uuid| {
        decisions::comment(
            f.state(),
            by(user),
            Path((company, decision)),
            body(json!({"command_key": "x1", "body": "not mine"})),
        )
    };
    let ui_comment_as = |user: Uuid| {
        decisions::ui_comment(
            f.state(),
            by(user),
            Path(decision),
            Form(decisions::CommentForm {
                command_key: "x2".into(),
                body: "not mine".into(),
            }),
        )
    };
    for (user, company) in [
        (f.stranger, f.company),
        (f.stranger, f.other),
        (f.member, f.company),
    ] {
        assert_eq!(
            answer(submit(user, company, "s2", revision, "accept").await)
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            answer(comment_as(user, company).await).await.0,
            StatusCode::NOT_FOUND
        );
    }
    for user in [f.stranger, f.member] {
        assert_eq!(
            answer(ui_submit(user, "s2", "\"ok\"").await).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            answer(ui_comment_as(user).await).await.0,
            StatusCode::NOT_FOUND
        );
    }
    let comments: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_decision_comments WHERE decision_id = $1",
    )
    .bind(decision)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    assert_eq!(comments, 2, "only the owner's comments are stored");
    assert_eq!(
        answer(decisions::read(f.state(), by(f.stranger), Path((f.other, decision))).await)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        answer(decisions::page(f.state(), by(f.stranger), Path(decision)).await)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    // The page's own submission applies, and the API with the same command replays it.
    let (status, section) = answer(ui_submit(f.owner, "s3", "\"ok\"").await).await;
    assert_eq!(status, StatusCode::OK);
    let section = section.as_str().unwrap();
    assert!(
        section.contains("Decision submitted")
            && section.contains("Decided: <strong>accept</strong>"),
        "{section}"
    );
    let (status, submitted) =
        answer(submit(f.owner, f.company, "s3", revision, "accept").await).await;
    assert_eq!(
        (status, submitted["replayed"].clone()),
        (StatusCode::OK, json!(true)),
        "{submitted}"
    );
    assert_eq!(
        answer(submit(f.owner, f.company, "s3", revision, "revise").await)
            .await
            .0,
        StatusCode::CONFLICT
    );
    f.run_until("the decided run succeeds", async || {
        f.run_state(run).await == "succeeded"
    })
    .await;
    let (_, page) = answer(decisions::page(f.state(), by(f.owner), Path(decision)).await).await;
    assert!(
        page.as_str()
            .unwrap()
            .contains("Decided: <strong>accept</strong>")
    );
    assert_eq!(
        answer(decisions::page(f.state(), by(f.owner), Path(Uuid::new_v4())).await)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
}

#[path = "decision_review_tests.rs"]
mod review;

#[tokio::test]
async fn financial_decision_routes_refuse_before_proposal_and_saved_choice() {
    Box::pin(financial_decision_routes_refuse(false)).await;
    Box::pin(financial_decision_routes_refuse(true)).await;
}

async fn financial_decision_routes_refuse(settled: bool) {
    use crate::application::session::{SessionId, VerifiedSession};
    use axum::{
        body::Body,
        http::{Method, Request},
        routing::{get, post},
    };
    use tower::ServiceExt;

    let Some(f) = Fixture::new().await else {
        return;
    };
    let reviewer = owner_principal(&f).await;
    let (_, version) = f
        .published(
            f.owner,
            f.company,
            decision_source(Uuid::new_v4(), reviewer),
        )
        .await;
    let binding = f.bound(f.owner, f.company, version).await;
    let (status, started) = f
        .start(
            f.owner,
            f.company,
            binding,
            "protected-saved-decision",
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let run = uuid(&started["run_id"]);
    let decide = async || {
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM workflow_decisions WHERE run_id=$1")
            .bind(run)
            .fetch_optional(f.persistence.pool())
            .await
            .unwrap()
    };
    f.run_until("the original ordinary decision parks", async || {
        decide().await.is_some()
    })
    .await;
    let id = decide().await.unwrap();
    let api = format!("/api/companies/{}/workflow-decisions/{id}", f.company);
    let page = format!("/ui/workflow-decisions/{id}");
    let router = |engine| {
        axum::Router::new()
            .route(
                "/api/companies/{company_id}/workflow-decisions/{decision_id}",
                get(decisions::read),
            )
            .route(
                "/api/companies/{company_id}/workflow-decisions/{decision_id}/submit",
                post(decisions::submit),
            )
            .route("/ui/workflow-decisions/{decision_id}", get(decisions::page))
            .route(
                "/ui/workflow-decisions/{decision_id}/submit",
                post(decisions::ui_submit),
            )
            .route(
                "/ui/workflow-decisions/{decision_id}/comments",
                post(decisions::ui_comment),
            )
            .with_state(engine)
    };
    let send = |router: &axum::Router,
                method: Method,
                uri: String,
                kind: &'static str,
                value: String,
                htmx: bool| {
        let router = router.clone();
        let actor = f.owner;
        async move {
            let mut request = Request::builder()
                .method(method)
                .uri(uri)
                .header("Content-Type", kind);
            if htmx {
                request = request.header("HX-Request", "true");
            }
            let mut request = request.body(Body::from(value)).unwrap();
            request.extensions_mut().insert(VerifiedSession {
                user_id: actor,
                session_id: SessionId(Uuid::new_v4()),
            });
            answer(router.oneshot(request).await.unwrap()).await
        }
    };
    let ordinary = router(f.state().0);
    let (status, view) = send(
        &ordinary,
        Method::GET,
        api.clone(),
        "application/json",
        String::new(),
        false,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["decision_id"], json!(id));
    let (status, full) = send(
        &ordinary,
        Method::GET,
        page.clone(),
        "text/html",
        String::new(),
        false,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(full.as_str().unwrap().contains("hx-disabled-elt"));
    let (status, fragment) = send(
        &ordinary,
        Method::POST,
        format!("{page}/comments"),
        "application/x-www-form-urlencoded",
        "command_key=ordinary-comment&body=distinct-ordinary-body".into(),
        true,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        fragment
            .as_str()
            .unwrap()
            .contains("distinct-ordinary-body")
    );
    let payload = json!({"command_key":"ordinary-choice","expected_revision":view["revision"],
         "expected_artifact":view["artifact_digest"],"choice":"accept","data":"protected-data"});
    if settled {
        let (status, submission) = send(
            &ordinary,
            Method::POST,
            format!("{api}/submit"),
            "application/json",
            payload.to_string(),
            false,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{submission}");
        assert_eq!(submission["replayed"], json!(false));
    }
    let saved = async || {
        sqlx::query_as::<_, (Value, i64)>(
        "SELECT to_jsonb(decision), (SELECT count(*) FROM workflow_decision_comments WHERE decision_id=$1)
           FROM workflow_decisions AS decision WHERE id=$1",
    ).bind(id).fetch_one(f.persistence.pool()).await.unwrap()
    };
    let unchanged = saved().await;
    assert_eq!(unchanged.0["choice"].as_str(), settled.then_some("accept"));
    // Simulate hostile saved metadata in the private fixture. Production admission
    // cannot create this decision, and the snapshot guard remains in effect afterwards.
    let mut classification = f.persistence.pool().begin().await.unwrap();
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *classification)
        .await
        .unwrap();
    sqlx::query("ALTER TABLE workflow_runs DISABLE TRIGGER workflow_run_snapshot_immutable")
        .execute(&mut *classification)
        .await
        .unwrap();
    let changed = sqlx::query("UPDATE workflow_runs SET params=params||'{\"meta_financial_scope\":null}'::jsonb WHERE (company_id,id)=($1,$2)")
        .bind(f.company).bind(run).execute(&mut *classification).await.unwrap();
    assert_eq!(changed.rows_affected(), 1);
    sqlx::query("ALTER TABLE workflow_runs ENABLE TRIGGER workflow_run_snapshot_immutable")
        .execute(&mut *classification)
        .await
        .unwrap();
    classification.commit().await.unwrap();
    let name = format!("r38_decision_head_{}", Uuid::new_v4().simple());
    sqlx::raw_sql(&format!("CREATE ROLE {name}; GRANT USAGE ON SCHEMA public TO {name};
        GRANT SELECT ON workflow_runs,workflow_run_budgets,workflow_escalation_decisions,workflow_escalation_cases TO {name};
        GRANT SELECT (company_id,id,run_id,execution_id) ON workflow_decisions TO {name};"))
        .execute(f.persistence.pool()).await.unwrap();
    let options = f
        .persistence
        .pool()
        .connect_options()
        .as_ref()
        .clone()
        .options([("role", name.as_str())]);
    let restricted = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let forbidden = sqlx::query(
        "SELECT proposal_digest,choice,feedback,token_proposal FROM workflow_decisions WHERE id=$1",
    )
    .bind(id)
    .fetch_optional(&restricted)
    .await
    .unwrap_err();
    assert_eq!(
        forbidden
            .as_database_error()
            .and_then(|error| error.code())
            .as_deref(),
        Some("42501")
    );
    let engine = crate::infra::workflow::WorkflowEngine::for_tests(
        PostgresPersistence::with_credential_cipher(
            restricted.clone(),
            crate::adapters::persistence::credentials::CredentialCipher::for_test(),
        ),
    )
    .services();
    let guarded = router(engine);
    for (method, path, kind, payload, htmx) in [
        (
            Method::GET,
            api.clone(),
            "application/json",
            String::new(),
            false,
        ),
        (Method::GET, page.clone(), "text/html", String::new(), false),
        (Method::GET, page.clone(), "text/html", String::new(), true),
        (
            Method::POST,
            format!("{api}/submit"),
            "application/json",
            payload.to_string(),
            false,
        ),
        (
            Method::POST,
            format!("{api}/submit"),
            "application/json",
            json!({"command_key":"ordinary-choice","expected_revision":view["revision"],
                "expected_artifact":view["artifact_digest"],"choice":"revise","data":"changed-protected"}).to_string(),
            false,
        ),
        (
            Method::POST,
            format!("{page}/submit"),
            "application/x-www-form-urlencoded",
            "command_key=decline-ui&choice=accept".into(),
            true,
        ),
        (
            Method::POST,
            format!("{page}/comments"),
            "application/x-www-form-urlencoded",
            "command_key=ordinary-comment&body=must-not-replay".into(),
            true,
        ),
    ] {
        let (status, response) = send(&guarded, method, path, kind, payload, htmx).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{response}");
        assert!(!response.to_string().contains("distinct-ordinary-body"));
        assert!(!response.to_string().contains("protected-data"));
        assert!(!response.to_string().contains("changed-protected"));
    }
    assert_eq!(saved().await, unchanged);
    restricted.close().await;
    sqlx::raw_sql(&format!("DROP OWNED BY {name}; DROP ROLE {name}"))
        .execute(f.persistence.pool())
        .await
        .unwrap();
}
