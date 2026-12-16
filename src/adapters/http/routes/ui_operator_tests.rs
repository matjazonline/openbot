//! The operator pages over real sessions and a real database. The operator here belongs to no
//! company, which is the usual case.
use super::*;
use crate::{
    adapters::{
        http::{auth::require_auth, security::browser_security, session::SessionAuthority},
        persistence::local_agents::test_support::Fixture,
    },
    application::workflow::capacity::WorkflowCapacity,
    use_cases::user::UserPersistence,
};
use axum::{
    body::{Body, to_bytes},
    http::{Request, header},
    middleware,
};
use tower::ServiceExt;

#[derive(Clone)]
struct TestState {
    operator: Arc<OperatorCompanyUseCases>,
    users: Arc<UserUseCases>,
    config: Arc<AppConfig>,
}
impl FromRef<TestState> for Arc<OperatorCompanyUseCases> {
    fn from_ref(state: &TestState) -> Self {
        state.operator.clone()
    }
}
impl FromRef<TestState> for Arc<UserUseCases> {
    fn from_ref(state: &TestState) -> Self {
        state.users.clone()
    }
}
impl FromRef<TestState> for Arc<AppConfig> {
    fn from_ref(state: &TestState) -> Self {
        state.config.clone()
    }
}

struct App {
    f: Fixture,
    router: Router,
    sessions: Arc<SessionAuthority>,
}

struct Answer {
    status: StatusCode,
    location: Option<String>,
    body: String,
}

impl App {
    async fn new() -> Option<Self> {
        let f = Fixture::new().await?;
        sqlx::query("UPDATE users SET email_verified_at=CURRENT_TIMESTAMP")
            .execute(&f.database.pool)
            .await
            .unwrap();
        let operator = f.persistence.get_by_id(f.stranger).await.unwrap().unwrap();
        let mut config = AppConfig::for_test();
        config.operator_emails = vec![EmailAddress::from(operator.email.as_str())];
        let config = Arc::new(config);
        let sessions = Arc::new(SessionAuthority::new(&config, f.persistence.clone()));
        let state = TestState {
            operator: Arc::new(OperatorCompanyUseCases::new(
                f.persistence.clone(),
                f.persistence.clone(),
            )),
            users: Arc::new(UserUseCases::new(
                Arc::new(crate::infra::argon2_password_hasher()),
                f.persistence.clone(),
                "test-operator-attempt-key".into(),
            )),
            config: config.clone(),
        };
        let router = router()
            .route_layer(middleware::from_fn_with_state(
                sessions.clone(),
                require_auth,
            ))
            .with_state(state)
            .layer(middleware::from_fn_with_state(config, browser_security));
        Some(Self {
            f,
            router,
            sessions,
        })
    }

    async fn send(&self, actor: Uuid, origin: &str, path: &str, form: Option<&str>) -> Answer {
        let user = self.f.persistence.get_by_id(actor).await.unwrap().unwrap();
        let cookie = self.sessions.cookie(&user).await.unwrap();
        let request = Request::builder()
            .method(if form.is_some() { "POST" } else { "GET" })
            .uri(path)
            .header(header::HOST, "localhost")
            .header(header::ORIGIN, origin)
            .header(
                header::COOKIE,
                format!("{}={}", cookie.name(), cookie.value()),
            )
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(form.unwrap_or_default().to_owned()))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let location = response
            .headers()
            .get(header::LOCATION)
            .map(|value| value.to_str().unwrap().to_owned());
        Answer {
            status: response.status(),
            location,
            body: String::from_utf8(
                to_bytes(response.into_body(), 1024 * 1024)
                    .await
                    .unwrap()
                    .to_vec(),
            )
            .unwrap(),
        }
    }

    async fn get(&self, path: &str) -> Answer {
        self.send(self.f.stranger, "http://localhost", path, None)
            .await
    }

    async fn post(&self, path: &str, form: &str) -> Answer {
        self.send(self.f.stranger, "http://localhost", path, Some(form))
            .await
    }

    async fn limits(&self) -> (u16, u16, i64) {
        let installed = self.f.persistence.capacity().await.unwrap();
        (
            installed.policy.global(),
            installed.policy.company(),
            installed.revision,
        )
    }

    async fn own_limit(&self) -> Option<i32> {
        sqlx::query_scalar("SELECT job_limit FROM workflow_company_capacity WHERE company_id=$1")
            .bind(self.f.company)
            .fetch_optional(&self.f.database.pool)
            .await
            .unwrap()
    }
}

const LIST: &str = "/ui/operator/companies";

#[tokio::test]
async fn operator_companies_do_not_exist_for_anyone_else() {
    let Some(app) = App::new().await else { return };
    let company = format!("{LIST}/{}", app.f.company);
    let requests = [
        (LIST.to_owned(), None),
        (format!("{LIST}/live"), None),
        (format!("{LIST}?page=-1"), None),
        (company.clone(), None),
        (format!("{company}/live"), None),
        (
            format!("{LIST}/limits"),
            Some("total=20&per_company=4&expected_revision=1"),
        ),
        // A malformed limit must not answer differently from a good one.
        (
            format!("{LIST}/limits"),
            Some("total=x&per_company=4&expected_revision=1"),
        ),
        (format!("{company}/limit"), Some("limit=5")),
        (format!("{company}/limit"), Some("limit=x")),
    ];
    // The company's own owner, its admin and a member.
    for actor in [app.f.owner, app.f.admin, app.f.member] {
        for (path, form) in &requests {
            let answer = app.send(actor, "http://localhost", path, *form).await;
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "{path}");
            assert!(!answer.body.contains("Cloudroom"), "{path}");
        }
    }
    let forged = app
        .send(
            app.f.stranger,
            "https://elsewhere.example",
            &format!("{company}/limit"),
            Some("limit=5"),
        )
        .await;
    assert_eq!(forged.status, StatusCode::FORBIDDEN);
    assert_eq!(app.limits().await, (16, 2, 1));
    assert_eq!(app.own_limit().await, None);
}

#[tokio::test]
async fn operator_companies_saves_the_limits_and_explains_a_refusal() {
    let Some(app) = App::new().await else { return };
    let page = app.get(LIST).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.body.contains("Cloudroom local") && page.body.contains("Cloudroom foreign"));
    assert!(
        page.body
            .contains(r#"name="total" min="2" max="1024" required value="16""#)
    );
    assert!(page.body.contains("These are the defaults."));

    let save = format!("{LIST}/limits");
    let saved = app
        .post(&save, "total=20&per_company=4&expected_revision=1")
        .await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER);
    assert_eq!(saved.location.as_deref(), Some(LIST));
    assert_eq!(app.limits().await, (20, 4, 2));

    // A second operator still looking at the old page.
    let stale = app
        .post(&save, "total=30&per_company=4&expected_revision=1")
        .await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    assert!(stale.body.contains("changed by someone else"));
    assert!(stale.body.contains(r#"name="expected_revision" value="2""#));
    assert!(stale.body.contains(r#"required value="20""#));

    for (form, typed, reason) in [
        (
            "total=10&per_company=10&expected_revision=2",
            r#"required value="10""#,
            "below the total of 10",
        ),
        (
            "total=%3Cb%3E&per_company=1&expected_revision=2",
            r#"required value="&lt;b&gt;""#,
            "whole number",
        ),
        (
            "total=1025&per_company=1&expected_revision=2",
            r#"required value="1025""#,
            "between 2 and 1024",
        ),
    ] {
        let refused = app.post(&save, form).await;
        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY, "{form}");
        assert!(refused.body.contains(typed), "{form}");
        assert!(refused.body.contains(reason), "{form}");
    }
    assert_eq!(app.limits().await, (20, 4, 2));
}

#[tokio::test]
async fn operator_companies_sets_and_clears_one_companys_limit() {
    let Some(app) = App::new().await else { return };
    sqlx::query("UPDATE companies SET name='</title><img src=x>' WHERE id=$1")
        .bind(app.f.company)
        .execute(&app.f.database.pool)
        .await
        .unwrap();
    let path = format!("{LIST}/{}", app.f.company);
    let page = app.get(&path).await;
    assert_eq!(page.status, StatusCode::OK);
    assert!(
        page.body
            .contains("<title>&lt;/title&gt;&lt;img src=x&gt; - Mail Agents</title>")
    );
    assert!(!page.body.contains("<img src=x"));
    assert!(page.body.contains("No unfinished runs."));

    let save = format!("{path}/limit");
    let saved = app.post(&save, "limit=5").await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER);
    assert_eq!(saved.location.as_deref(), Some(path.as_str()));
    assert_eq!(app.own_limit().await, Some(5));
    let live = app.get(&format!("{LIST}/live")).await;
    assert!(live.body.contains("0 / 5") && live.body.contains("own limit"));
    assert!(!live.body.contains("<img src=x"));

    let refused = app.post(&save, "limit=16").await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(refused.body.contains("below the total of 16"));
    assert_eq!(app.own_limit().await, Some(5));

    // The total drops under the company's limit: the page says what applies.
    app.post(
        &format!("{LIST}/limits"),
        "total=4&per_company=1&expected_revision=1",
    )
    .await;
    assert!(app.get(&path).await.body.contains("only 3 applies"));

    assert_eq!(
        app.post(&save, "limit=").await.status,
        StatusCode::SEE_OTHER
    );
    assert_eq!(app.own_limit().await, None);

    let unknown = format!("{LIST}/{}", Uuid::new_v4());
    assert_eq!(app.get(&unknown).await.status, StatusCode::NOT_FOUND);
    let unknown = app.post(&format!("{unknown}/limit"), "limit=2").await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn operator_companies_search_is_bounded_and_escaped() {
    let Some(app) = App::new().await else { return };
    let found = app.get(&format!("{LIST}?q=FOREIGN")).await;
    assert!(found.body.contains("Cloudroom foreign") && !found.body.contains("Cloudroom local"));
    let none = app.get(&format!("{LIST}?q=%22%3E%3Cimg%3E")).await;
    assert!(none.body.contains("No company matches that search."));
    assert!(!none.body.contains(r#""><img>"#));
    for query in [
        format!("q={}", "a".repeat(101)),
        "page=-1".into(),
        "page=201".into(),
    ] {
        let refused = app.get(&format!("{LIST}?{query}")).await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST, "{query}");
    }
}
