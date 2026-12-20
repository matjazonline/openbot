use super::*;
use crate::{
    adapters::{
        http::{auth::require_auth, security::browser_security, session::SessionAuthority},
        persistence::local_agents::test_support::Fixture,
    },
    entities::{
        skill_bundle::{MAX_SKILL_ASSET_BYTES, MAX_SKILL_FILES, SkillFile},
        value_objects::EmailAddress,
    },
    use_cases::user::UserPersistence,
};
use axum::{
    body::{Body, to_bytes},
    extract::FromRef,
    http::{HeaderValue, Request, header},
    middleware,
};
use serde_json::{Value, json};
use tower::ServiceExt;

#[derive(Clone)]
struct TestState {
    skills: Arc<SkillUseCases>,
    learning: Arc<LearningUseCases>,
    users: Arc<UserUseCases>,
    config: Arc<AppConfig>,
}
impl FromRef<TestState> for Arc<SkillUseCases> {
    fn from_ref(s: &TestState) -> Self {
        s.skills.clone()
    }
}
impl FromRef<TestState> for Arc<LearningUseCases> {
    fn from_ref(s: &TestState) -> Self {
        s.learning.clone()
    }
}
impl FromRef<TestState> for Arc<UserUseCases> {
    fn from_ref(s: &TestState) -> Self {
        s.users.clone()
    }
}
impl FromRef<TestState> for Arc<AppConfig> {
    fn from_ref(s: &TestState) -> Self {
        s.config.clone()
    }
}

async fn app(f: &Fixture) -> (Router, Arc<SessionAuthority>) {
    sqlx::query("UPDATE users SET email_verified_at=CURRENT_TIMESTAMP WHERE id=$1")
        .bind(f.owner)
        .execute(&f.database.pool)
        .await
        .unwrap();
    let owner = f.persistence.get_by_id(f.owner).await.unwrap().unwrap();
    let mut config = AppConfig::for_test();
    config.operator_emails = vec![EmailAddress::from(owner.email.as_str())];
    let config = Arc::new(config);
    let authority = Arc::new(SessionAuthority::new(&config, f.persistence.clone()));
    let state = TestState {
        skills: Arc::new(SkillUseCases::new(
            f.persistence.clone(),
            f.persistence.clone(),
            f.persistence.clone(),
        )),
        learning: Arc::new(LearningUseCases::new(f.persistence.clone())),
        users: Arc::new(UserUseCases::new(
            Arc::new(crate::infra::argon2_password_hasher()),
            f.persistence.clone(),
            "test-skill-attempt-key".into(),
        )),
        config: config.clone(),
    };
    let layers = super::super::layer_skills::router_for::<
        super::super::layer_skills::LayerSkillRouteState,
    >()
    .with_state(super::super::layer_skills::LayerSkillRouteState {
        skill_use_cases: state.skills.clone(),
        workflow: crate::infra::workflow::WorkflowEngine::for_tests(f.persistence.as_ref().clone())
            .services(),
    });
    (
        router()
            .with_state(state)
            .merge(layers)
            .route_layer(middleware::from_fn_with_state(
                authority.clone(),
                require_auth,
            ))
            .layer(middleware::from_fn_with_state(config, browser_security)),
        authority,
    )
}

async fn cookie(f: &Fixture, authority: &SessionAuthority, actor: Uuid) -> HeaderValue {
    let user = f.persistence.get_by_id(actor).await.unwrap().unwrap();
    let cookie = authority.cookie(&user).await.unwrap();
    format!("{}={}", cookie.name(), cookie.value())
        .parse()
        .unwrap()
}
fn request(
    method: &str,
    path: &str,
    cookie: &HeaderValue,
    bytes: Vec<u8>,
    content_type: &str,
) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "localhost")
        .header(header::ORIGIN, "http://localhost")
        .header(header::COOKIE, cookie)
        .header(header::CONTENT_TYPE, content_type)
        .body(Body::from(bytes))
        .unwrap()
}
async fn value(response: Response) -> Value {
    serde_json::from_slice(
        &to_bytes(response.into_body(), SKILL_JSON_BODY_LIMIT)
            .await
            .unwrap(),
    )
    .unwrap()
}
fn payload(slug: &str) -> Value {
    json!({"slug":slug,"name":"Directory skill","description":"Use its files.","instructions":"Use scripts/check.py.\n","files":[]})
}

#[tokio::test]
async fn layer_skill_reads_and_mutations_reauthorize_through_mounted_routes() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    sqlx::query("UPDATE users SET email_verified_at=CURRENT_TIMESTAMP WHERE id=$1")
        .bind(f.stranger)
        .execute(&f.database.pool)
        .await
        .unwrap();
    let (app, authority) = app(&f).await;
    let owner = cookie(&f, &authority, f.owner).await;
    let stranger = cookie(&f, &authority, f.stranger).await;
    let root = |company| {
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM departments WHERE company_id=$1 AND is_root")
            .bind(company)
            .fetch_one(&f.database.pool)
    };
    let home = root(f.company).await.unwrap();
    let foreign_home = root(f.foreign).await.unwrap();
    let mut fixtures = Vec::new();
    for (company, department) in [(f.company, home), (f.foreign, foreign_home)] {
        let desk = crate::adapters::persistence::test_support::create_channel(
            &f.persistence,
            company,
            crate::application::ports::channel::ChannelWrite {
                name: "Skill attachment desk".into(),
                slug: "skill-attachment-desk".into(),
                department_id: Some(crate::entities::department::DepartmentId::new(department)),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .id;
        let workflow = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO workflow_definitions (company_id, id, managing_department_id, revision, title, description, source)
             VALUES ($1, $2, $3, 1, 'Skill attachment workflow', '', $4)",
        ).bind(company).bind(workflow).bind(department).bind(
            "version: 1\nname: Draft\nsteps:\n  draft:\n    type: agent.run\n",
        ).execute(&f.database.pool).await.unwrap();
        fixtures.push([department, desk, workflow]);
    }
    let send = |method, path: String, session, body: Value| {
        app.clone().oneshot(request(
            method,
            &path,
            session,
            serde_json::to_vec(&body).unwrap(),
            "application/json",
        ))
    };
    let mut skill_ids = Vec::new();
    for slug in ["first-layer-skill", "second-layer-skill"] {
        let response = send(
            "POST",
            format!("/api/companies/{}/skills", f.company),
            &owner,
            payload(slug),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let skill: Skill = serde_json::from_value(value(response).await).unwrap();
        skill_ids.push(skill.id);
    }
    for (index, kind) in ["departments", "channels", "workflows"]
        .into_iter()
        .enumerate()
    {
        let (id, foreign_id) = (fixtures[0][index], fixtures[1][index]);
        let api = format!("/api/companies/{}/{kind}/{id}/skills", f.company);
        let ui = format!("/ui/{kind}/{id}/skills");
        let company_query = format!("?company_id={}", f.company);
        let step_query = if kind == "workflows" {
            "?step_key=draft"
        } else {
            ""
        };
        let mut payload = json!({"skill_id": skill_ids[0]});
        if kind == "workflows" {
            payload["step_key"] = json!("draft");
        }
        let foreign_url = format!("/api/companies/{}/{kind}/{foreign_id}/skills", f.company);
        for (path, session) in [(api.clone(), &stranger), (foreign_url, &owner)] {
            let response = send("POST", path, session, payload.clone()).await.unwrap();
            assert!(matches!(
                response.status(),
                StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
            ));
        }
        let response = send("POST", api.clone(), &owner, payload).await.unwrap();
        assert_eq!(response.status(), StatusCode::CREATED, "{kind}");
        let first = value(response).await["attachment"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let response = app
            .clone()
            .oneshot(request(
                "POST",
                &format!("{ui}{company_query}"),
                &owner,
                format!("skill_id={}&step_key=draft", skill_ids[1]).into_bytes(),
                "application/x-www-form-urlencoded",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{kind}");
        let response = send("GET", format!("{api}{step_query}"), &owner, Value::Null)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let list = value(response).await;
        assert_eq!(list.as_array().unwrap().len(), 2);
        let second = list[1]["id"].as_str().unwrap();
        let response = app
            .clone()
            .oneshot(request(
                "POST",
                &format!("{ui}/{second}/move{company_query}"),
                &owner,
                b"direction=up&step_key=draft".to_vec(),
                "application/x-www-form-urlencoded",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let response = send("GET", format!("{api}{step_query}"), &owner, Value::Null)
            .await
            .unwrap();
        assert_eq!(value(response).await[0]["id"], second);

        let mut order = json!({"attachment_ids": [first, second]});
        if kind == "workflows" {
            order["step_key"] = json!("draft");
        }
        let response = send("PUT", format!("{api}/order"), &owner, order.clone())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(value(response).await[0]["id"], first);
        let response = send(
            "DELETE",
            format!("{api}/{second}{step_query}"),
            &owner,
            Value::Null,
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let response = send("PUT", format!("{api}/order"), &owner, order)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let response = app
            .clone()
            .oneshot(request(
                "POST",
                &format!("{ui}/{first}/detach{company_query}"),
                &owner,
                b"step_key=draft".to_vec(),
                "application/x-www-form-urlencoded",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let response = send("GET", format!("{api}{step_query}"), &owner, Value::Null)
            .await
            .unwrap();
        assert_eq!(value(response).await, json!([]));
    }
}

#[tokio::test]
async fn skill_history_diff_restore_and_usage_reauthorize_mounted_routes() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    sqlx::query("UPDATE users SET email_verified_at=CURRENT_TIMESTAMP WHERE id=$1")
        .bind(f.stranger)
        .execute(&f.database.pool)
        .await
        .unwrap();
    let (app, authority) = app(&f).await;
    let owner = cookie(&f, &authority, f.owner).await;
    let stranger = cookie(&f, &authority, f.stranger).await;
    let send = |method, path: String, session, body: Value| {
        app.clone().oneshot(request(
            method,
            &path,
            session,
            serde_json::to_vec(&body).unwrap(),
            "application/json",
        ))
    };
    let company = f.company;
    let response = send(
        "POST",
        format!("/api/companies/{company}/skills"),
        &owner,
        payload("mounted-history"),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let skill: Skill = serde_json::from_value(value(response).await).unwrap();
    let (id, first) = (skill.id, skill.current_revision_id);
    let api = format!("/api/companies/{company}/skills/{id}");
    let ui = format!("/ui/companies/{company}/skills/{id}");
    let mut edit = payload("mounted-history");
    edit["instructions"] = json!("Second revision instructions.");
    edit["expected_revision_id"] = json!(first);
    let response = send("PUT", api.clone(), &owner, edit).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let skill: Skill = serde_json::from_value(value(response).await).unwrap();
    let second = skill.current_revision_id;
    for url in [
        format!("{api}/revisions"),
        format!("{api}/where-used"),
        format!("{ui}/diff?from={first}&to={second}"),
    ] {
        let response = send("GET", url.clone(), &owner, Value::Null).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{url}");
        let denied = send("GET", url.clone(), &stranger, Value::Null)
            .await
            .unwrap();
        assert!(
            matches!(
                denied.status(),
                StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
            ),
            "{url}"
        );
    }
    let url = format!("{api}/revisions/{first}/restore");
    let payload = json!({"expected_revision_id": second});
    let denied = send("POST", url.clone(), &stranger, payload.clone())
        .await
        .unwrap();
    assert!(matches!(
        denied.status(),
        StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
    ));
    let (one, two) = tokio::join!(
        send("POST", url.clone(), &owner, payload.clone()),
        send("POST", url, &owner, payload),
    );
    let (one, two) = (one.unwrap().status(), two.unwrap().status());
    assert!(matches!(
        (one, two),
        (StatusCode::OK, StatusCode::CONFLICT) | (StatusCode::CONFLICT, StatusCode::OK)
    ));
    let late = app
        .clone()
        .oneshot(request(
            "POST",
            &format!("{ui}/revisions/{first}/restore"),
            &owner,
            format!("expected_revision_id={second}").into_bytes(),
            "application/x-www-form-urlencoded",
        ))
        .await
        .unwrap();
    assert_eq!(late.status(), StatusCode::OK);
    let fragment = to_bytes(late.into_body(), SKILL_JSON_BODY_LIMIT)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&fragment).contains("modified concurrently"));
}

#[tokio::test]
async fn skill_revision_history_bounds_large_asset_requests_through_both_routes() {
    use crate::entities::access_level::AccessLevel;
    use crate::use_cases::skill::SkillManagementPersistence;

    let Some(f) = Fixture::new().await else {
        return;
    };
    sqlx::query("UPDATE users SET email_verified_at=CURRENT_TIMESTAMP WHERE id=$1")
        .bind(f.admin)
        .execute(&f.database.pool)
        .await
        .unwrap();
    let (app, authority) = app(&f).await;
    let owner = cookie(&f, &authority, f.owner).await;
    let admin = cookie(&f, &authority, f.admin).await;
    let mut input = payload("large-history");
    input["access_level"] = json!(6);
    input["files"] = json!([
        SkillFile::from_bytes(
            "assets/example.bin".into(),
            &vec![0x71; MAX_SKILL_ASSET_BYTES / 2],
            false
        )
        .unwrap(),
        SkillFile::from_bytes(
            "assets/second.bin".into(),
            &vec![0x38; MAX_SKILL_ASSET_BYTES / 2],
            false
        )
        .unwrap(),
    ]);
    let response = app
        .clone()
        .oneshot(request(
            "POST",
            &format!("/api/companies/{}/skills", f.company),
            &owner,
            serde_json::to_vec(&input).unwrap(),
            "application/json",
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let first: Skill = serde_json::from_value(value(response).await).unwrap();
    let mut current = first.current_revision_id;
    let mut second = current;
    for edit in 2..=35 {
        let updated = SkillManagementPersistence::update_company(
            &*f.persistence,
            f.owner,
            f.company,
            first.id,
            current,
            SkillWrite {
                slug: "large-history".into(),
                name: "Directory skill".into(),
                description: "Use its files.".into(),
                instructions: format!("Instruction version {edit}."),
                access_level: Some(AccessLevel::PUBLIC),
                files: None,
                required_tools: None,
                created_by: None,
            },
        )
        .await
        .unwrap();
        current = updated.current_revision_id;
        if edit == 2 {
            second = current;
        }
    }

    let suffix = format!("companies/{}/skills/{}", f.company, first.id);
    let get = |path: String, viewer: &HeaderValue| {
        app.clone()
            .oneshot(request("GET", &path, viewer, vec![], "application/json"))
    };
    let response = get(format!("/api/{suffix}/revisions"), &admin)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 24 * 1024).await.unwrap();
    let page: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(page["entries"].as_array().unwrap().len(), 32);
    assert_eq!(page["entries"][0]["number"], 35);
    let before = page["next_before"].as_i64().unwrap();
    for query in ["".into(), format!("?revision_before={before}")] {
        let response = get(format!("/ui/{suffix}{query}"), &admin).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
        let html = String::from_utf8_lossy(&body);
        if query.is_empty() {
            assert!(html.contains("Revision history (32)") && html.contains("Older revisions"));
            assert!(!html.contains(&first.current_revision_id.to_string()));
        } else {
            assert!(
                html.contains("Revision history (3)") && html.contains("Requires access level L6")
            );
            assert!(!html.contains("Instruction version 2."));
        }
    }
    let tail = value(
        get(
            format!("/api/{suffix}/revisions?revision_before={before}"),
            &admin,
        )
        .await
        .unwrap(),
    )
    .await;
    let entries = tail["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[2]["id"], json!(first.current_revision_id));
    assert_eq!(entries[2]["readable"], false);
    assert!(entries[2]["created_by"].is_null());

    let path = format!(
        "/ui/{suffix}/diff?from={}&to={second}",
        first.current_revision_id
    );
    assert_eq!(
        get(path.clone(), &admin).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    let diff = get(path, &owner).await.unwrap();
    assert_eq!(diff.status(), StatusCode::OK);
    let body = to_bytes(diff.into_body(), 24 * 1024).await.unwrap();
    let html = String::from_utf8_lossy(&body);
    assert!(html.contains("Instruction version 2.") && html.contains("example.bin"));
    assert!(!html.contains("Instruction version 35."));
}

#[tokio::test]
async fn library_skill_text_writers_refuse_missing_and_stale_revisions() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (app, authority) = app(&f).await;
    let owner = cookie(&f, &authority, f.owner).await;
    let input = payload("library-conflict");
    let write = |path: &str, data: &Value| {
        app.clone().oneshot(request(
            if path == "/api/skill-library" {
                "POST"
            } else {
                "PUT"
            },
            path,
            &owner,
            serde_json::to_vec(data).unwrap(),
            "application/json",
        ))
    };
    let initial: Skill =
        serde_json::from_value(value(write("/api/skill-library", &input).await.unwrap()).await)
            .unwrap();
    let path = format!("/api/skill-library/{}", initial.id);
    assert_eq!(
        write(&path, &input).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    let mut winner = input.clone();
    winner["expected_revision_id"] = json!(initial.current_revision_id);
    winner["instructions"] = json!("Committed winner.");
    let saved = write(&path, &winner).await.unwrap();
    assert_eq!(saved.status(), StatusCode::OK);
    let saved: Skill = serde_json::from_value(value(saved).await).unwrap();
    assert_eq!(
        write(&path, &winner).await.unwrap().status(),
        StatusCode::CONFLICT
    );

    for (expected, message) in [
        (None, "expected_revision_id is required"),
        (Some(initial.current_revision_id), "modified concurrently"),
    ] {
        let mut fields = vec![
            ("slug", "library-conflict".to_owned()),
            ("name", "Directory skill".to_owned()),
            ("description", "Use its files.".to_owned()),
            ("instructions", "Stale form.".to_owned()),
        ];
        if let Some(expected) = expected {
            fields.push(("expected_revision_id", expected.to_string()));
        }
        let response = app
            .clone()
            .oneshot(request(
                "PUT",
                &format!("/ui/skill-library/{}", initial.id),
                &owner,
                serde_urlencoded::to_string(fields).unwrap().into_bytes(),
                "application/x-www-form-urlencoded",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let html = to_bytes(response.into_body(), SKILL_FORM_BODY_LIMIT)
            .await
            .unwrap();
        assert!(String::from_utf8_lossy(&html).contains(message));
    }
    let stored = app
        .oneshot(request("GET", &path, &owner, vec![], "application/json"))
        .await
        .unwrap();
    let stored: Skill = serde_json::from_value(value(stored).await).unwrap();
    assert_eq!(stored.current_revision_id, saved.current_revision_id);
    assert_eq!(stored.instructions, "Committed winner.");
}

#[tokio::test]
async fn skill_bundle_http_maximum_json_uses_the_real_company_and_operator_routes() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (app, authority) = app(&f).await;
    let owner = cookie(&f, &authority, f.owner).await;
    let files: Vec<_> = (0..MAX_SKILL_FILES)
        .map(|n| {
            SkillFile::from_bytes(
                format!("assets/file-{n:03}.bin"),
                &vec![n as u8; MAX_SKILL_ASSET_BYTES / MAX_SKILL_FILES],
                n == 0,
            )
            .unwrap()
        })
        .collect();
    let mut input = payload("maximum-directory");
    input["files"] = serde_json::to_value(&files).unwrap();
    let bytes = serde_json::to_vec(&input).unwrap();
    assert!(bytes.len() > SKILL_FORM_BODY_LIMIT);
    assert!(bytes.len() < SKILL_JSON_BODY_LIMIT * 3 / 4);
    for uri in [
        format!("/api/companies/{}/skills", f.company),
        "/api/skill-library".into(),
    ] {
        let response = app
            .clone()
            .oneshot(request(
                "POST",
                &uri,
                &owner,
                bytes.clone(),
                "application/json",
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let created: Skill = serde_json::from_value(value(response).await).unwrap();
        assert_eq!(created.files, files);
        assert_eq!(created.instructions, "Use scripts/check.py.\n");
        let read = app
            .clone()
            .oneshot(request(
                "GET",
                &format!("{uri}/{}", created.id),
                &owner,
                vec![],
                "application/json",
            ))
            .await
            .unwrap();
        assert_eq!(read.status(), StatusCode::OK);
        assert_eq!(
            serde_json::from_value::<Skill>(value(read).await)
                .unwrap()
                .files,
            files
        );
        let listed = app
            .clone()
            .oneshot(request("GET", &uri, &owner, vec![], "application/json"))
            .await
            .unwrap();
        assert_eq!(listed.status(), StatusCode::OK);
        let bytes = to_bytes(listed.into_body(), SKILL_JSON_BODY_LIMIT)
            .await
            .unwrap();
        assert!(
            bytes.len() < 4096,
            "Lists must not multiply asset bodies by the page size"
        );
        let list: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(list["items"][0]["file_count"], MAX_SKILL_FILES);
        assert!(list["items"][0].get("files").is_none());
    }
}

#[tokio::test]
async fn skill_bundle_http_json_body_boundary_rejects_before_writing() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (app, authority) = app(&f).await;
    let owner = cookie(&f, &authority, f.owner).await;
    for (suffix, length, status) in [
        ("at-limit", SKILL_JSON_BODY_LIMIT, StatusCode::CREATED),
        (
            "over-limit",
            SKILL_JSON_BODY_LIMIT + 1,
            StatusCode::PAYLOAD_TOO_LARGE,
        ),
    ] {
        let mut bytes = serde_json::to_vec(&payload(suffix)).unwrap();
        bytes.resize(length, b' ');
        for uri in [
            format!("/api/companies/{}/skills", f.company),
            "/api/skill-library".into(),
        ] {
            let response = app
                .clone()
                .oneshot(request(
                    "POST",
                    &uri,
                    &owner,
                    bytes.clone(),
                    "application/json",
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), status, "{uri} length {length}");
        }
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM skills WHERE (company_id=$1 OR company_id IS NULL) AND slug='over-limit'")
        .bind(f.company).fetch_one(&f.database.pool).await.unwrap();
    assert_eq!(count, 0);
}

fn multipart(bytes: &[u8]) -> Vec<u8> {
    let mut body = b"--skill-boundary\r\nContent-Disposition: form-data; name=\"bundle\"; filename=\"skill.zip\"\r\nContent-Type: application/zip\r\n\r\n".to_vec();
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n--skill-boundary--\r\n");
    body
}

#[path = "http_bundle_tests.rs"]
mod bundles;

#[test]
#[ignore = "explicit browser fixture generator"]
fn dump_skill_bundle_browser_fixtures() {
    let directory = std::path::PathBuf::from(
        std::env::var_os("SKILL_BUNDLE_BROWSER_FIXTURES")
            .expect("set SKILL_BUNDLE_BROWSER_FIXTURES"),
    );
    std::fs::create_dir_all(&directory).unwrap();
    let now = chrono::Utc::now();
    let rev1_id = Uuid::from_u128(903);
    let skill = Skill {
        access_level: crate::entities::access_level::AccessLevel::PUBLIC,
        unit_id: None,
        id: Uuid::from_u128(901),
        company_id: Some(Uuid::from_u128(902)),
        slug: crate::entities::value_objects::SkillSlug::parse("script-directory").unwrap(),
        current_revision_id: rev1_id,
        revision_number: 1,
        name: "Script directory".into(),
        description: "Use its bundled script.".into(),
        instructions: "Run scripts/check.py with assets/data.bin.\n".into(),
        files: vec![
            SkillFile::from_bytes(
                "scripts/check.py".into(),
                b"#!/usr/bin/env python3\nprint('native-skill-script-ok')\n",
                true,
            )
            .unwrap(),
            SkillFile::from_bytes("assets/data.bin".into(), b"\0\xff\r\n", false).unwrap(),
        ],
        required_tools: Vec::new(),
        created_by: crate::entities::creation::CreationProvenance::system(),
        created_at: now,
        updated_at: now,
    };
    let revisions = [crate::entities::skill::SkillRevisionSummary {
        id: rev1_id,
        number: 1,
        access_level: skill.access_level,
        readable: true,
        created_by: Some(skill.created_by.clone()),
        source: Some(crate::entities::skill::SkillRevisionSource::Manual),
        restored_from_id: None,
        restored_from_number: None,
        created_at: now,
    }];
    let where_used = crate::entities::skill::SkillWhereUsed::default();
    let draft = pages::SkillDraft::stored(&skill);
    let summaries = [crate::entities::skill::SkillSummary::from(&skill)];
    let render = |error, notice| {
        pages::company_skills_section(&pages::SkillSection {
            units: &[],
            default_unit: None,
            company_id: skill.company_id,
            skills: &summaries,
            next_url: None,
            previous_url: None,
            draft: Some(&draft),
            error,
            notice,
            editable: true,
            detail: pages::SkillDetailPanels {
                revisions: &revisions,
                revision_next_before: None,
                where_used: Some(&where_used),
                revision_usage: None,
            },
        })
    };
    std::fs::write(
        directory.join("page.html"),
        pages::base_layout("Skill directories", &render(None, None)),
    )
    .unwrap();
    std::fs::write(
        directory.join("success.html"),
        render(None, Some("Skill directory imported.")),
    )
    .unwrap();
    std::fs::write(
        directory.join("failure.html"),
        render(Some("Invalid skill ZIP. Choose another file."), None),
    )
    .unwrap();
    std::fs::write(
        directory.join("files.html"),
        pages::skill_bundle_files(&skill),
    )
    .unwrap();
    std::fs::write(
        directory.join("skill.zip"),
        archive::encode(&skill).unwrap(),
    )
    .unwrap();
    // Feedback learning 04/06: revision history with compare and restore (`skill-history.html`),
    // the diff fragment the compare form loads, and the section after restoring Rev #1.
    let revision =
        |id: u128, number: i32, instructions: &str, restored_from: Option<(Uuid, i32)>| {
            crate::entities::skill::SkillRevision {
                access_level: crate::entities::access_level::AccessLevel::PUBLIC,
                slug: crate::entities::value_objects::SkillSlug::parse("test-skill").unwrap(),
                id: Uuid::from_u128(id),
                number,
                instructions: instructions.into(),
                company_id: skill.company_id,
                skill_id: skill.id,
                name: skill.name.clone(),
                description: skill.description.clone(),
                files: skill.files.clone(),
                required_tools: skill.required_tools.clone(),
                created_by: skill.created_by.clone(),
                decision_id: None,
                created_at: now,
                restored_from_id: restored_from.map(|(id, _)| id),
                restored_from_number: restored_from.map(|(_, number)| number),
            }
        };
    let first = revision(903, 1, "Ask for the policy number first.\n", None);
    let second = revision(904, 2, "Ask for photos of the damage first.\n", None);
    let restored = revision(
        905,
        3,
        "Ask for the policy number first.\n",
        Some((first.id, 1)),
    );
    let history = |current: &crate::entities::skill::SkillRevision,
                   revisions: &[crate::entities::skill::SkillRevision],
                   notice: Option<&str>| {
        let stored = Skill {
            access_level: crate::entities::access_level::AccessLevel::PUBLIC,
            current_revision_id: current.id,
            revision_number: current.number,
            instructions: current.instructions.clone(),
            ..skill.clone()
        };
        let draft = pages::SkillDraft::stored(&stored);
        let summaries = [crate::entities::skill::SkillSummary::from(&stored)];
        let revisions: Vec<_> = revisions
            .iter()
            .map(|revision| crate::entities::skill::SkillRevisionSummary {
                id: revision.id,
                number: revision.number,
                access_level: revision.access_level,
                readable: true,
                created_by: Some(revision.created_by.clone()),
                source: Some(revision.source()),
                restored_from_id: revision.restored_from_id,
                restored_from_number: revision.restored_from_number,
                created_at: revision.created_at,
            })
            .collect();
        pages::company_skills_section(&pages::SkillSection {
            units: &[],
            default_unit: None,
            company_id: skill.company_id,
            skills: &summaries,
            next_url: None,
            previous_url: None,
            draft: Some(&draft),
            error: None,
            notice,
            editable: true,
            detail: pages::SkillDetailPanels {
                revisions: &revisions,
                revision_next_before: None,
                where_used: Some(&where_used),
                revision_usage: None,
            },
        })
    };
    std::fs::write(
        directory.join("skill-history.html"),
        pages::base_layout(
            "Skill history",
            &history(&second, &[second.clone(), first.clone()], None),
        ),
    )
    .unwrap();
    std::fs::write(
        directory.join("skill-diff.html"),
        pages::skill_revision_diff_fragment(&first, &second),
    )
    .unwrap();
    std::fs::write(
        directory.join("skill-restored.html"),
        history(
            &restored,
            &[restored.clone(), second.clone(), first.clone()],
            Some("Skill revision restored."),
        ),
    )
    .unwrap();
    std::fs::write(directory.join("app.js"), pages::application_javascript()).unwrap();
    std::fs::write(
        directory.join("theme-init.js"),
        pages::theme_init_javascript(),
    )
    .unwrap();
}
