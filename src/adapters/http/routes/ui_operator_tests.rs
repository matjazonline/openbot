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
            .flatten()
    }
}

const LIST: &str = "/ui/operator/companies";

/// The deployment form, with the other limits at their defaults.
fn limits(total: &str, per_company: &str, revision: i64) -> String {
    format!(
        "total={total}&per_company={per_company}&trigger_runs=32&queued_runs=10000\
         &inbound_events=2&memory_calls=2&background_memory_calls=1&expected_revision={revision}"
    )
}

/// One company's form, with the other limits left blank.
fn own(jobs: &str, revision: i64) -> String {
    format!(
        "jobs={jobs}&trigger_runs=&queued_runs=&inbound_events=&memory_calls=\
         &background_memory_calls=&expected_revision={revision}"
    )
}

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
        (format!("{LIST}/limits"), Some(limits("20", "4", 1))),
        // A malformed limit must not answer differently from a good one.
        (format!("{LIST}/limits"), Some(limits("x", "4", 1))),
        (format!("{company}/limits"), Some(own("5", 0))),
        (format!("{company}/limits"), Some(own("x", 0))),
    ];
    // The company's own owner, its admin and a member.
    for actor in [app.f.owner, app.f.admin, app.f.member] {
        for (path, form) in &requests {
            let answer = app
                .send(actor, "http://localhost", path, form.as_deref())
                .await;
            assert_eq!(answer.status, StatusCode::NOT_FOUND, "{path}");
            assert!(!answer.body.contains("Cloudroom"), "{path}");
        }
    }
    let forged = app
        .send(
            app.f.stranger,
            "https://elsewhere.example",
            &format!("{company}/limits"),
            Some(&own("5", 0)),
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
    let saved = app.post(&save, &limits("20", "4", 1)).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER);
    assert_eq!(saved.location.as_deref(), Some(LIST));
    assert_eq!(app.limits().await, (20, 4, 2));

    // A second operator still looking at the old page.
    let stale = app.post(&save, &limits("30", "4", 1)).await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    assert!(stale.body.contains("changed by someone else"));
    assert!(stale.body.contains(r#"name="expected_revision" value="2""#));
    assert!(stale.body.contains(r#"required value="20""#));

    for (form, typed, reason) in [
        (
            limits("10", "10", 2),
            r#"required value="10""#,
            "below the total of 10",
        ),
        (
            limits("%3Cb%3E", "1", 2),
            r#"required value="&lt;b&gt;""#,
            "whole number",
        ),
        (
            limits("1025", "1", 2),
            r#"required value="1025""#,
            "between 2 and 1024",
        ),
        (
            limits("20", "4", 2).replace("inbound_events=2", "inbound_events=4"),
            r#"name="inbound_events" min="1" max="3" required value="4""#,
            "Inbound events at once must be between 1 and 3",
        ),
    ] {
        let refused = app.post(&save, &form).await;
        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY, "{form}");
        assert!(refused.body.contains(typed), "{form}");
        assert!(refused.body.contains(reason), "{form}");
    }
    assert_eq!(app.limits().await, (20, 4, 2));

    let work = limits("20", "4", 2).replace("trigger_runs=32", "trigger_runs=50");
    assert_eq!(app.post(&save, &work).await.status, StatusCode::SEE_OTHER);
    assert_eq!(
        app.f
            .persistence
            .capacity()
            .await
            .unwrap()
            .work
            .trigger_runs,
        50
    );
    let company = app.get(&format!("{LIST}/{}", app.f.company)).await;
    assert!(company.body.contains("0 / 50") && company.body.contains("Default: 50"));
    // The page script shows the form's pending label only in a marked element.
    assert!(company.body.contains("<span data-label>Save limits</span>"));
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

    let save = format!("{path}/limits");
    let saved = app.post(&save, &own("5", 0)).await;
    assert_eq!(saved.status, StatusCode::SEE_OTHER);
    assert_eq!(saved.location.as_deref(), Some(path.as_str()));
    assert_eq!(app.own_limit().await, Some(5));
    let live = app.get(&format!("{LIST}/live")).await;
    assert!(live.body.contains("0 / 5") && live.body.contains("own limit"));
    assert!(!live.body.contains("<img src=x"));

    // A second operator still looking at the page from before that save.
    let stale = app.post(&save, &own("7", 0)).await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    assert!(stale.body.contains(r#"name="expected_revision" value="1""#));
    assert!(
        stale
            .body
            .contains(r#"value="5" aria-describedby="jobs-hint""#)
    );

    let refused = app.post(&save, &own("16", 1)).await;
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(refused.body.contains("below the total of 16"));
    assert_eq!(app.own_limit().await, Some(5));

    // The total drops under the company's limit: the page says what applies.
    app.post(&format!("{LIST}/limits"), &limits("4", "1", 1))
        .await;
    assert!(app.get(&path).await.body.contains("only 3 applies"));

    assert_eq!(
        app.post(&save, &own("", 1)).await.status,
        StatusCode::SEE_OTHER
    );
    assert_eq!(app.own_limit().await, None);

    let work = own("", 2).replace("queued_runs=", "queued_runs=250");
    assert_eq!(app.post(&save, &work).await.status, StatusCode::SEE_OTHER);
    let page = app.get(&path).await;
    assert!(page.body.contains("0 / 250") && page.body.contains("0 / 32"));

    let unknown = format!("{LIST}/{}", Uuid::new_v4());
    assert_eq!(app.get(&unknown).await.status, StatusCode::NOT_FOUND);
    let unknown = app.post(&format!("{unknown}/limits"), &own("2", 0)).await;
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
