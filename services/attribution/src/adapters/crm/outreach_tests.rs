//! Unsubscribe links, the prospect-link setting, prospect links and their clicks
//! over the production router, real sessions, keys and PostgreSQL (plan 04).
use super::crm_tests::{Crm, join_all};
use super::*;
use axum::http::HeaderMap;
use serde_json::{Value, json};

const DESTINATION: &str = "https://shop.merchant.com/offer";

/// A boxed request future, so different requests can compete in one `join_all`.
type Task<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = (StatusCode, Value)> + 'a>>;

pub(crate) struct Out {
    pub(crate) w: Crm,
    pub(crate) defs: String,
    pub(crate) writer: String,
    pub(crate) links: String,
}

pub(crate) fn id(v: &Value) -> &str {
    v["id"].as_str().unwrap()
}
fn code(result: &(StatusCode, Value)) -> (StatusCode, Option<&str>) {
    (result.0, result.1["code"].as_str())
}

/// A response read whole, for pages that are HTML rather than JSON.
pub(crate) struct Raw {
    pub(crate) status: StatusCode,
    pub(crate) headers: HeaderMap,
    pub(crate) body: String,
}
pub(crate) async fn raw(app: &Router, request: Request<Body>) -> Raw {
    let r = app.clone().oneshot(request).await.unwrap();
    let status = r.status();
    let headers = r.headers().clone();
    let bytes = axum::body::to_bytes(r.into_body(), 1024 * 1024)
        .await
        .unwrap();
    Raw {
        status,
        headers,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

impl Out {
    pub(crate) async fn new() -> Self {
        let w = Crm::new().await;
        let store = w.store().clone();
        let defs = Crm::issue(&w.c, &store, &["definitions:write"]).await;
        let writer = Crm::issue(&w.c, &store, &["activities:write"]).await;
        let links = Crm::issue(&w.c, &store, &["links:write"]).await;
        Self {
            w,
            defs,
            writer,
            links,
        }
    }
    pub(crate) fn app(&self) -> &Router {
        &self.w.c.f.app
    }
    pub(crate) fn pool(&self) -> &sqlx::PgPool {
        self.w.pool()
    }
    pub(crate) fn setting_path(&self) -> String {
        format!(
            "/v1/stores/{}/prospect-links",
            self.w.store().as_str().unwrap()
        )
    }
    pub(crate) async fn setting(&self, enabled: bool, acknowledge: bool) -> (StatusCode, Value) {
        self.w
            .user(
                "PUT",
                &self.setting_path(),
                Some(json!({"enabled":enabled,"acknowledge_legal_basis":acknowledge})),
            )
            .await
    }
    pub(crate) async fn enable(&self) {
        let r = self.setting(true, true).await;
        assert_eq!(r.0, StatusCode::OK, "{}", r.1);
    }
    pub(crate) async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(self.pool())
            .await
            .unwrap()
    }
    pub(crate) async fn unsubscribe_link(&self, key: &str, body: Value) -> (StatusCode, Value) {
        self.w
            .key(key, "POST", "/v1/unsubscribe-links", Some(body))
            .await
    }
    pub(crate) async fn token_for(&self, profile: &Value, kind: &str, value: &str) -> String {
        let r = self
            .unsubscribe_link(
                &self.writer,
                json!({"profile_id":profile["id"],"identifier":{"kind":kind,"value":value}}),
            )
            .await;
        assert!(r.0.is_success(), "{}", r.1);
        r.1["url"]
            .as_str()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap()
            .to_owned()
    }
    pub(crate) async fn page(&self, method: &str, token: &str, form: Option<&str>) -> Raw {
        let mut builder = Request::builder().method(method).uri(format!("/u/{token}"));
        if form.is_some() {
            builder = builder.header("content-type", "application/x-www-form-urlencoded");
        }
        let body = form.map_or(Body::empty(), |f| Body::from(f.to_owned()));
        raw(self.app(), builder.body(body).unwrap()).await
    }
    pub(crate) async fn prospect(
        &self,
        profile: &Value,
        ad: &Value,
        destination: &str,
    ) -> (StatusCode, Value) {
        self.w
            .key(
                &self.links,
                "POST",
                "/v1/prospect-links",
                Some(json!({"profile_id":profile["id"],"ad_id":ad["id"],"destination":destination,"placement":"email"})),
            )
            .await
    }
    pub(crate) async fn ad(&self, name: &str) -> Value {
        change(
            &self.w.c.f,
            "POST",
            "/v1/ads",
            json!({"store_id":self.w.store(),"campaign_id":self.w.c.campaign["id"],"name":name,"advertised_product_id":null}),
        )
        .await
    }
    pub(crate) async fn click(&self, code: &str, headers: &[(&str, &str)]) -> Raw {
        let mut builder = Request::builder().method("GET").uri(format!("/r/{code}"));
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        raw(self.app(), builder.body(Body::empty()).unwrap()).await
    }
    /// Moves a link's creation time back, so the creation scanner rule does not apply.
    pub(crate) async fn age(&self, link: &Value, seconds: i64) {
        sqlx::query("UPDATE attribution_links SET created_at=clock_timestamp()-make_interval(secs=>$2) WHERE id=$1")
            .bind(Uuid::parse_str(id(link)).unwrap())
            .bind(seconds as f64)
            .execute(self.pool())
            .await
            .unwrap();
    }
    pub(crate) async fn clicked(&self) -> Vec<Value> {
        sqlx::query_scalar("SELECT jsonb_build_object('key',activity_key,'campaign_id',campaign_id,'ad_id',ad_id,'actor_kind',actor_kind,'actor_id',actor_id,'properties',properties,'occurred_at',occurred_at) FROM attribution_activities WHERE type_name='link.clicked' ORDER BY received_at,id")
            .fetch_all(self.pool())
            .await
            .unwrap()
    }
    pub(crate) async fn reserved_type(&self) -> Value {
        sqlx::query_scalar("SELECT jsonb_build_object('id',id,'revision',revision,'channel',channel,'direction',direction,'properties',properties,'stage',stage,'enabled',enabled) FROM attribution_activity_types WHERE name='link.clicked'")
            .fetch_one(self.pool())
            .await
            .unwrap()
    }
    pub(crate) async fn patch_reserved(&self, change: Value) -> (StatusCode, Value) {
        let t = self.reserved_type().await;
        let mut body = change;
        body["revision"] = t["revision"].clone();
        self.w
            .key(
                &self.defs,
                "PATCH",
                &format!("/v1/activity-types/{}", id(&t)),
                Some(body),
            )
            .await
    }
    pub(crate) async fn enrollment(&self, profile: &Value) -> Value {
        sqlx::query_scalar("SELECT jsonb_build_object('id',id,'ad_id',ad_id,'stage',stage,'revision',revision,'actor_kind',actor_kind) FROM attribution_enrollments WHERE profile_id=$1")
            .bind(Uuid::parse_str(id(profile)).unwrap())
            .fetch_one(self.pool())
            .await
            .unwrap()
    }
    pub(crate) async fn funnel(&self) {
        let path = format!("/v1/campaigns/{}/stages", id(&self.w.c.campaign));
        let (_, current) = self.w.key(&self.defs, "GET", &path, None).await;
        let r = self
            .w
            .key(&self.defs, "PUT", &path, Some(json!({"revision":current["revision"],"stages":["contacted","replied","won","lost"],"final_stages":["won","lost"]})))
            .await;
        assert_eq!(r.0, StatusCode::OK, "{}", r.1);
        for stage in ["contacted", "replied", "won"] {
            let r = self
                .w
                .key(&self.defs, "POST", "/v1/activity-types", Some(json!({"name":format!("step.{stage}"),"channel":"email","direction":"outbound","stage":stage})))
                .await;
            assert!(r.0.is_success(), "{}", r.1);
        }
    }
    pub(crate) async fn act(&self, profile: &Value, key: &str, stage: &str) -> (StatusCode, Value) {
        self.w
            .key(&self.writer, "POST", "/v1/activities", Some(json!({"activity_key":key,"profile_id":profile["id"],"type":format!("step.{stage}"),"occurred_at":Utc::now().to_rfc3339(),"campaign_id":self.w.c.campaign["id"]})))
            .await
    }
    pub(crate) async fn close(self) {
        self.w.c.f.close().await;
    }
}

/// No `/u` response names the address, the profile or the company, or sets a cookie.
fn private_page(page: &Raw, secrets: &[&str]) {
    assert!(
        page.headers["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/html"),
        "{:?}",
        page.headers
    );
    assert!(!page.headers.contains_key("set-cookie"));
    assert_eq!(page.headers["cache-control"], "no-store");
    assert_eq!(page.headers["referrer-policy"], "no-referrer");
    for secret in secrets {
        assert!(!page.body.contains(secret), "page leaks {secret}");
        for (name, value) in &page.headers {
            assert!(
                !value.to_str().unwrap_or("").contains(secret),
                "header {name} leaks {secret}"
            );
        }
    }
}

#[tokio::test]
async fn attribution_unsubscribe_links_creation_scopes_and_refusals() {
    let o = Out::new().await;
    let store = o.w.store().clone();
    let profiles_only = o.w.key.clone();
    let both = Crm::issue(&o.w.c, &store, &["activities:write", "profiles:write"]).await;
    let ana = o.w.person("ana@shop.com").await;
    let body =
        json!({"profile_id":ana["id"],"identifier":{"kind":"email","value":" ANA@Shop.com "}});
    let first = o.unsubscribe_link(&o.writer, body.clone()).await;
    assert_eq!(first.0, StatusCode::CREATED, "{}", first.1);
    let url = first.1["url"].as_str().unwrap().to_owned();
    let origin = o.w.c.f.setup.identity.config.public_origin.to_string();
    let token = url.strip_prefix(&format!("{origin}u/")).unwrap();
    assert!(
        crate::application::crm::outreach::token_shape(token),
        "{url}"
    );
    assert_eq!(
        first.1["headers"],
        json!({"List-Unsubscribe":format!("<{url}>"),"List-Unsubscribe-Post":"List-Unsubscribe=One-Click"})
    );
    // Either scope admits a key; a repeat by any writer returns the same link.
    for key in [&profiles_only, &both, &o.writer] {
        let again = o.unsubscribe_link(key, body.clone()).await;
        assert_eq!((again.0, &again.1["url"]), (StatusCode::OK, &json!(url)));
    }
    let user = o
        .w
        .user(
            "POST",
            "/v1/unsubscribe-links",
            Some(json!({"store_id":store,"profile_id":ana["id"],"identifier":{"kind":"email","value":"ana@shop.com"}})),
        )
        .await;
    assert_eq!((user.0, &user.1["url"]), (StatusCode::OK, &json!(url)));
    assert_eq!(
        o.unsubscribe_link(&o.links, body.clone()).await.0,
        StatusCode::FORBIDDEN,
        "links:write is not enough"
    );
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_unsubscribe_tokens")
            .await,
        1
    );
    // A phone gets its own link.
    let (code_, phone) = o
        .w
        .resolve(json!({"identifiers":[{"kind":"phone","value":"+38640111222"}],"kind":"person"}))
        .await;
    assert!(code_.is_success(), "{phone}");
    let r = o
        .unsubscribe_link(
            &o.writer,
            json!({"profile_id":phone["id"],"identifier":{"kind":"phone","value":"+38640111222"}}),
        )
        .await;
    assert_eq!(r.0, StatusCode::CREATED, "{}", r.1);
    // Refusals.
    let unknown = o
        .unsubscribe_link(&o.writer, json!({"profile_id":Uuid::new_v4(),"identifier":{"kind":"email","value":"ana@shop.com"}}))
        .await;
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
    let foreign = o
        .unsubscribe_link(
            &o.writer,
            json!({"profile_id":ana["id"],"identifier":{"kind":"email","value":"bob@shop.com"}}),
        )
        .await;
    assert_eq!(
        code(&foreign),
        (StatusCode::BAD_REQUEST, Some("identifier_unknown"))
    );
    let domain = o
        .unsubscribe_link(
            &o.writer,
            json!({"profile_id":ana["id"],"identifier":{"kind":"domain","value":"shop.com"}}),
        )
        .await;
    assert_eq!(
        code(&domain),
        (StatusCode::BAD_REQUEST, Some("identifier_invalid"))
    );
    let bob = o.w.person("bob@quiet-mail.com").await;
    let r =
        o.w.key(
            &o.w.key,
            "POST",
            "/v1/suppressions",
            Some(json!({"kind":"email","value":"bob@quiet-mail.com","reason":"bounced"})),
        )
        .await;
    assert!(r.0.is_success(), "{}", r.1);
    let suppressed = o
        .unsubscribe_link(&o.writer, json!({"profile_id":bob["id"],"identifier":{"kind":"email","value":"bob@quiet-mail.com"}}))
        .await;
    assert_eq!(
        code(&suppressed),
        (StatusCode::CONFLICT, Some("suppressed"))
    );
    let cy = o.w.person("cy@blocked-mail.com").await;
    let r =
        o.w.key(
            &o.w.key,
            "POST",
            "/v1/suppressions",
            Some(json!({"kind":"domain","value":"blocked-mail.com","reason":"operator"})),
        )
        .await;
    assert!(r.0.is_success(), "{}", r.1);
    let by_domain = o
        .unsubscribe_link(&o.writer, json!({"profile_id":cy["id"],"identifier":{"kind":"email","value":"cy@blocked-mail.com"}}))
        .await;
    assert_eq!(code(&by_domain), (StatusCode::CONFLICT, Some("suppressed")));
    // A key of another store cannot reach this store's profile.
    let other = change(
        &o.w.c.f,
        "POST",
        "/v1/stores",
        json!({"name":"Other","timezone":"UTC"}),
    )
    .await;
    let other_key = Crm::issue(&o.w.c, &other["id"], &["activities:write"]).await;
    assert_eq!(
        o.unsubscribe_link(&other_key, body).await.0,
        StatusCode::NOT_FOUND
    );
    o.close().await;
}

#[tokio::test]
async fn attribution_unsubscribe_page_get_changes_nothing_and_post_stops() {
    let o = Out::new().await;
    let ana = o.w.person("ana@shop.com").await;
    let enrolled =
        o.w.key(
            &o.w.key,
            "POST",
            "/v1/enrollments",
            Some(json!({"campaign_id":o.w.c.campaign["id"],"profile_id":ana["id"]})),
        )
        .await;
    assert_eq!(enrolled.0, StatusCode::CREATED, "{}", enrolled.1);
    let token = o.token_for(&ana, "email", "ana@shop.com").await;
    let company = o.w.c.f.upstream.company.0.to_string();
    let secrets = ["ana@shop.com", id(&ana), company.as_str()];
    for method in ["GET", "HEAD"] {
        let page = o.page(method, &token, None).await;
        assert_eq!(page.status, StatusCode::OK);
        private_page(&page, &secrets);
        if method == "GET" {
            assert!(page.body.contains(&format!("action=\"/u/{token}\"")));
            assert!(
                page.body
                    .contains("name=\"List-Unsubscribe\" value=\"One-Click\"")
            );
        }
    }
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_suppressions")
            .await,
        0,
        "a GET or HEAD changes nothing"
    );
    assert_eq!(o.enrollment(&ana).await["stage"], Value::Null);
    // The button's form body.
    let done = o
        .page("POST", &token, Some("List-Unsubscribe=One-Click"))
        .await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.body);
    assert!(done.body.contains("unsubscribed"));
    private_page(&done, &secrets);
    let entry: (String, String, String) = sqlx::query_as(
        "SELECT reason,actor_kind,actor_id::text FROM attribution_suppressions WHERE kind='email' AND value='ana@shop.com'",
    )
    .fetch_one(o.pool())
    .await
    .unwrap();
    let token_id: String =
        sqlx::query_scalar("SELECT id::text FROM attribution_unsubscribe_tokens WHERE token=$1")
            .bind(&token)
            .fetch_one(o.pool())
            .await
            .unwrap();
    assert_eq!(
        entry,
        ("asked".into(), "recipient".into(), token_id.clone())
    );
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_audit WHERE actor_kind='recipient' AND action='suppression.create'")
            .await,
        1
    );
    assert_eq!(
        o.enrollment(&ana).await["stage"],
        "stopped",
        "stopped in the same transaction"
    );
    // Repeats, with or without a body, write nothing more.
    for body in [Some("List-Unsubscribe=One-Click"), None] {
        let again = o.page("POST", &token, body).await;
        assert_eq!(again.status, StatusCode::OK);
        private_page(&again, &secrets);
    }
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_suppressions")
            .await,
        1
    );
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_audit WHERE actor_kind='recipient'")
            .await,
        1
    );
    // A mailbox provider's one-click POST for another address.
    let bob = o.w.person("bob@shop.com").await;
    let bob_token = o.token_for(&bob, "email", "bob@shop.com").await;
    let one_click = o
        .page("POST", &bob_token, Some("List-Unsubscribe=One-Click"))
        .await;
    assert_eq!(one_click.status, StatusCode::OK);
    private_page(&one_click, &["bob@shop.com", id(&bob)]);
    let r =
        o.w.key(
            &o.w.key,
            "POST",
            "/v1/contactability",
            Some(json!({"identifiers":[{"kind":"email","value":"bob@shop.com"}]})),
        )
        .await;
    assert_eq!(r.1["results"][0]["status"], "suppressed", "{}", r.1);
    // Unknown and malformed tokens get the same not-valid page, without a write.
    let unknown = "A".repeat(43);
    for bad in [unknown.as_str(), "short", "%2e%2e"] {
        for method in ["GET", "POST"] {
            let page = o
                .page(method, bad, Some("List-Unsubscribe=One-Click"))
                .await;
            assert_eq!(page.status, StatusCode::NOT_FOUND, "{bad}");
            assert!(page.body.contains("not valid"));
            private_page(&page, &secrets);
        }
    }
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_suppressions")
            .await,
        2
    );
    o.close().await;
}

#[tokio::test]
async fn attribution_unsubscribe_failures_never_confirm() {
    let mut o = Out::new().await;
    let ana = o.w.person("ana@shop.com").await;
    let token = o.token_for(&ana, "email", "ana@shop.com").await;
    let form = Some("List-Unsubscribe=One-Click");
    // A storage error before commit.
    sqlx::query("ALTER TABLE attribution_suppressions ADD CONSTRAINT reject_fixture CHECK (false)")
        .execute(o.pool())
        .await
        .unwrap();
    let failed = o.page("POST", &token, form).await;
    assert_eq!(failed.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(failed.headers["retry-after"], "1");
    assert!(failed.body.contains("not recorded"), "{}", failed.body);
    private_page(&failed, &["ana@shop.com"]);
    sqlx::query("ALTER TABLE attribution_suppressions DROP CONSTRAINT reject_fixture")
        .execute(o.pool())
        .await
        .unwrap();
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_suppressions")
            .await,
        0
    );
    // The tenant's admission is full.
    let company = o.w.c.f.upstream.company;
    let held: Vec<_> = (0..8)
        .map(|_| o.w.c.f.setup.admission.enter(company).unwrap())
        .collect();
    for method in ["GET", "POST"] {
        let busy = o.page(method, &token, form).await;
        assert_eq!(busy.status, StatusCode::TOO_MANY_REQUESTS);
        assert!(busy.body.contains("not recorded"));
        private_page(&busy, &["ana@shop.com"]);
    }
    drop(held);
    // The commit acknowledgement is lost after PostgreSQL committed.
    let proxy = super::wire_proxy::Proxy::new(&o.w.c.f._database.options).await;
    let direct = o.w.c.f.setup.store.pool.clone();
    o.w.c.f.setup.store.pool = proxy.pool.clone();
    rebuild(&mut o.w.c.f);
    proxy.mode.store(1, Ordering::Release);
    let app = o.app().clone();
    let pending_token = token.clone();
    let pending = tokio::spawn(async move {
        raw(
            &app,
            Request::builder()
                .method("POST")
                .uri(format!("/u/{pending_token}"))
                .body(Body::from("List-Unsubscribe=One-Click"))
                .unwrap(),
        )
        .await
    });
    proxy.observed().await;
    let lost = tokio::time::timeout(Duration::from_secs(15), pending)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(lost.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(lost.body.contains("could not confirm"), "{}", lost.body);
    private_page(&lost, &["ana@shop.com"]);
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_suppressions")
            .await,
        1,
        "the real COMMIT succeeded before its acknowledgement was lost"
    );
    let retry = o.page("POST", &token, form).await;
    assert_eq!(retry.status, StatusCode::OK, "{}", retry.body);
    proxy.close().await;
    o.w.c.f.setup.store.pool = direct;
    rebuild(&mut o.w.c.f);
    // A deleted company: nothing is recorded, with the same page as any refusal.
    let bob = o.w.person("bob@shop.com").await;
    let bob_token = o.token_for(&bob, "email", "bob@shop.com").await;
    o.w.c.f.upstream.mode.store(5, Ordering::Release);
    o.w.c.f.service.refresh(company, None).await.unwrap();
    let refused = o.page("POST", &bob_token, form).await;
    assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(refused.body.contains("not recorded"));
    private_page(&refused, &["bob@shop.com"]);
    let entries: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM attribution_suppressions WHERE value='bob@shop.com'",
    )
    .fetch_one(&o.w.c.f._database.pool)
    .await
    .unwrap();
    assert_eq!(entries, 0);
    o.close().await;
}

#[tokio::test]
async fn attribution_unsubscribe_competing_one_click_posts_record_one_entry() {
    let o = Out::new().await;
    let ana = o.w.person("ana@shop.com").await;
    let token = o.token_for(&ana, "email", "ana@shop.com").await;
    let results = join_all(
        (0..8)
            .map(|_| async {
                let page = o
                    .page("POST", &token, Some("List-Unsubscribe=One-Click"))
                    .await;
                (page.status, Value::String(page.body))
            })
            .collect(),
    )
    .await;
    for (status, body) in &results {
        assert_eq!(*status, StatusCode::OK, "{body}");
    }
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_suppressions")
            .await,
        1
    );
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_audit WHERE actor_kind='recipient'")
            .await,
        1
    );
    o.close().await;
}

/// An unsubscribe racing an activity for the same enrollment ends at `stopped`,
/// unless the activity committed a final stage first.
#[tokio::test]
async fn attribution_unsubscribe_racing_an_activity_stops_unless_final_first() {
    let o = Out::new().await;
    o.funnel().await;
    let mut outcomes = std::collections::BTreeMap::new();
    for round in 0..8 {
        let email = format!("race{round}@shop.com");
        let person = o.w.person(&email).await;
        let r = o.act(&person, &format!("start-{round}"), "contacted").await;
        assert_eq!(r.0, StatusCode::CREATED, "{}", r.1);
        let token = o.token_for(&person, "email", &email).await;
        let stage = if round % 2 == 0 { "won" } else { "replied" };
        let unsubscribe = async {
            let page = o
                .page("POST", &token, Some("List-Unsubscribe=One-Click"))
                .await;
            (page.status, Value::Null)
        };
        let race_key = format!("race-{round}");
        let activity = o.act(&person, &race_key, stage);
        let (a, b) = if round % 4 < 2 {
            let mut r = join_all(vec![Box::pin(unsubscribe) as Task, Box::pin(activity)]).await;
            (r.remove(0), r.remove(0))
        } else {
            let mut r = join_all(vec![Box::pin(activity) as Task, Box::pin(unsubscribe)]).await;
            let second = r.remove(1);
            (second, r.remove(0))
        };
        assert_eq!(a.0, StatusCode::OK);
        assert!(b.0.is_success(), "{}", b.1);
        let current = o.enrollment(&person).await;
        let causes: Vec<(Option<String>, String)> = sqlx::query_as(
            "SELECT to_stage,cause FROM attribution_enrollment_stage_changes WHERE enrollment_id=$1::uuid ORDER BY seq",
        )
        .bind(current["id"].as_str().unwrap())
        .fetch_all(o.pool())
        .await
        .unwrap();
        let last = causes.last().unwrap().clone();
        match current["stage"].as_str().unwrap() {
            "stopped" => assert_eq!(last, (Some("stopped".into()), "suppression".into())),
            "won" => {
                assert_eq!(stage, "won", "only a final stage outlives an unsubscribe");
                assert_eq!(last, (Some("won".into()), "activity".into()));
                assert!(!causes.iter().any(|c| c.1 == "suppression"));
            }
            other => panic!("round {round} ended at {other}: {causes:?}"),
        }
        *outcomes
            .entry(current["stage"].as_str().unwrap().to_owned())
            .or_insert(0) += 1;
    }
    assert!(outcomes.contains_key("stopped"), "{outcomes:?}");
    o.close().await;
}

#[tokio::test]
async fn attribution_prospect_settings_acknowledgement_audit_and_access() {
    let o = Out::new().await;
    let path = o.setting_path();
    let (status, initial) = o.w.user("GET", &path, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (
            &initial["enabled"],
            &initial["acknowledged_by"],
            &initial["acknowledged_at"]
        ),
        (&json!(false), &Value::Null, &Value::Null)
    );
    assert_eq!(
        code(&o.setting(true, false).await),
        (StatusCode::BAD_REQUEST, Some("acknowledgement_required"))
    );
    let everything = Crm::issue(
        &o.w.c,
        o.w.store(),
        &[
            "links:write",
            "profiles:write",
            "definitions:write",
            "activities:write",
        ],
    )
    .await;
    for method in ["GET", "PUT"] {
        let r =
            o.w.key(
                &everything,
                method,
                &path,
                Some(json!({"enabled":true,"acknowledge_legal_basis":true})),
            )
            .await;
        assert_eq!(
            r.0,
            StatusCode::FORBIDDEN,
            "a key never reads or changes it"
        );
    }
    for mode in [3, 8] {
        o.w.c.f.upstream.mode.store(mode, Ordering::Release);
        assert_eq!(
            o.setting(true, true).await.0,
            StatusCode::FORBIDDEN,
            "mode {mode} lacks integrations:manage"
        );
    }
    o.w.c.f.upstream.mode.store(0, Ordering::Release);
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_activity_types")
            .await,
        0
    );
    let (status, on) = o.setting(true, true).await;
    assert_eq!(status, StatusCode::OK, "{on}");
    assert_eq!(on["enabled"], true);
    let audit: (String, String, String) = sqlx::query_as(
        "SELECT actor_kind,actor_id::text,action FROM attribution_audit WHERE action LIKE 'store.prospect_links%'",
    )
    .fetch_one(o.pool())
    .await
    .unwrap();
    assert_eq!(audit.0, "user");
    assert_eq!(audit.2, "store.prospect_links_on");
    assert_eq!(
        on["acknowledged_by"],
        json!(audit.1),
        "the acknowledging user"
    );
    assert!(on["acknowledged_at"].is_string());
    let t = o.reserved_type().await;
    assert_eq!(
        (&t["channel"], &t["direction"], &t["stage"], &t["enabled"]),
        (
            &json!("link"),
            &json!("inbound"),
            &Value::Null,
            &json!(true)
        )
    );
    assert_eq!(
        t["properties"],
        json!([
            {"name":"link_id","type":"string","required":true,"max_length":2000},
            {"name":"scanner_rule","type":"number","required":true},
            {"name":"scanner_suspected","type":"boolean","required":true}
        ])
    );
    // Unchanged state writes nothing; off keeps the acknowledgement.
    assert_eq!(o.setting(true, true).await.1, on);
    let (_, off) = o.setting(false, false).await;
    assert_eq!(off["enabled"], false);
    assert_eq!(
        (&off["acknowledged_by"], &off["acknowledged_at"]),
        (&on["acknowledged_by"], &on["acknowledged_at"])
    );
    assert_eq!(o.setting(false, false).await.1, off);
    o.enable().await;
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM attribution_audit WHERE action LIKE 'store.prospect_links%' ORDER BY created_at,id",
    )
    .fetch_all(o.pool())
    .await
    .unwrap();
    assert_eq!(
        actions,
        [
            "store.prospect_links_on",
            "store.prospect_links_off",
            "store.prospect_links_on"
        ]
    );
    assert_eq!(o.reserved_type().await, t, "never recreated or altered");
    o.close().await;
}

#[tokio::test]
async fn attribution_prospect_settings_reserved_type_is_restricted() {
    let o = Out::new().await;
    o.enable().await;
    for change in [
        json!({"channel":"web"}),
        json!({"direction":"outbound"}),
        json!({"properties":[]}),
        json!({"stage":"replied","channel":"link"}),
    ] {
        assert_eq!(
            code(&o.patch_reserved(change).await),
            (StatusCode::BAD_REQUEST, Some("type_reserved"))
        );
    }
    let r = o.patch_reserved(json!({"stage":"replied"})).await;
    assert_eq!(r.0, StatusCode::OK, "{}", r.1);
    let r = o.patch_reserved(json!({"enabled":false})).await;
    assert_eq!((r.0, &r.1["enabled"]), (StatusCode::OK, &json!(false)));
    let declared =
        o.w.key(
            &o.defs,
            "POST",
            "/v1/activity-types",
            Some(json!({"name":"link.clicked","channel":"link","direction":"inbound"})),
        )
        .await;
    assert_eq!(
        code(&declared),
        (StatusCode::BAD_REQUEST, Some("type_reserved"))
    );
    let org = o.w.org("acme-corp.com").await;
    let recorded = o
        .w
        .key(&o.writer, "POST", "/v1/activities", Some(json!({"activity_key":"x","profile_id":org["id"],"type":"link.clicked","occurred_at":Utc::now().to_rfc3339(),"properties":{"link_id":"x","scanner_suspected":false,"scanner_rule":1}})))
        .await;
    assert_eq!(
        code(&recorded),
        (StatusCode::BAD_REQUEST, Some("type_reserved"))
    );
    o.close().await;
}

#[tokio::test]
async fn attribution_prospect_settings_competing_first_enables_create_one_type() {
    let o = Out::new().await;
    let results = join_all((0..8).map(|_| o.setting(true, true)).collect()).await;
    for (status, body) in &results {
        assert_eq!(*status, StatusCode::OK, "{body}");
        assert_eq!(body["enabled"], true);
    }
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_activity_types WHERE name='link.clicked'")
            .await,
        1
    );
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_audit WHERE action='store.prospect_links_on'")
            .await,
        1
    );
    o.close().await;
}

#[tokio::test]
async fn attribution_prospect_links_creation_refusals_variants_and_repeat() {
    let o = Out::new().await;
    let org = o.w.org("acme-corp.com").await;
    let ad = o.w.c.ad.clone();
    assert_eq!(
        code(&o.prospect(&org, &ad, DESTINATION).await),
        (StatusCode::CONFLICT, Some("prospect_links_off"))
    );
    o.enable().await;
    let person = o.w.person("ana@shop.com").await;
    assert_eq!(
        code(&o.prospect(&person, &ad, DESTINATION).await),
        (StatusCode::BAD_REQUEST, Some("profile_kind_invalid")),
        "D5: organizations only"
    );
    assert_eq!(
        o.prospect(&json!({"id":Uuid::new_v4()}), &ad, DESTINATION)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let quiet = o.w.org("quiet-corp.com").await;
    let r =
        o.w.key(
            &o.w.key,
            "POST",
            "/v1/suppressions",
            Some(json!({"kind":"domain","value":"quiet-corp.com","reason":"operator"})),
        )
        .await;
    assert!(r.0.is_success(), "{}", r.1);
    assert_eq!(
        code(&o.prospect(&quiet, &ad, DESTINATION).await),
        (StatusCode::CONFLICT, Some("suppressed"))
    );
    assert_eq!(
        code(
            &o.prospect(&org, &json!({"id":Uuid::new_v4()}), DESTINATION)
                .await
        ),
        (StatusCode::BAD_REQUEST, Some("ad_invalid"))
    );
    let disabled = o.ad("Disabled").await;
    let r = change(
        &o.w.c.f,
        "PATCH",
        &format!("/v1/ads/{}", id(&disabled)),
        json!({"enabled":false}),
    )
    .await;
    assert_eq!(r["enabled"], false);
    assert_eq!(
        code(&o.prospect(&org, &disabled, DESTINATION).await),
        (StatusCode::CONFLICT, Some("ad_disabled"))
    );
    assert_eq!(
        o.prospect(&org, &ad, "https://elsewhere.com/").await.0,
        StatusCode::NOT_FOUND,
        "an unapproved host, as for catalog links"
    );
    assert_eq!(
        o.prospect(&org, &ad, "https://shop.merchant.com/?ob_click=1")
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        o.w.key(&o.w.key, "POST", "/v1/prospect-links", Some(json!({"profile_id":org["id"],"ad_id":ad["id"],"destination":DESTINATION,"placement":"email"})))
            .await
            .0,
        StatusCode::FORBIDDEN,
        "links:write is required"
    );
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_links WHERE profile_id IS NOT NULL")
            .await,
        0,
        "no refusal stored anything"
    );
    // Created with implicit enrollment and the ad as variant; a repeat returns it.
    let (status, link) = o.prospect(&org, &ad, DESTINATION).await;
    assert_eq!(status, StatusCode::CREATED, "{link}");
    assert_eq!(link["profile_id"], org["id"]);
    let enrollment = o.enrollment(&org).await;
    assert_eq!(
        (&enrollment["ad_id"], &enrollment["actor_kind"]),
        (&ad["id"], &json!("merchant"))
    );
    let again = o
        .prospect(&org, &ad, "https://SHOP.merchant.com/offer")
        .await;
    assert_eq!((again.0, &again.1), (StatusCode::OK, &link));
    let other = o
        .prospect(&org, &ad, "https://shop.merchant.com/other")
        .await;
    assert_eq!(
        other.0,
        StatusCode::CREATED,
        "another destination is another link"
    );
    let second = o.ad("Second").await;
    assert_eq!(
        code(&o.prospect(&org, &second, DESTINATION).await),
        (StatusCode::CONFLICT, Some("variant_conflict"))
    );
    // An enrollment without a variant (created by hand or by an activity) adopts the ad.
    let plain = o.w.org("plain-corp.com").await;
    let r =
        o.w.key(
            &o.w.key,
            "POST",
            "/v1/enrollments",
            Some(json!({"campaign_id":o.w.c.campaign["id"],"profile_id":plain["id"]})),
        )
        .await;
    assert_eq!(r.0, StatusCode::CREATED, "{}", r.1);
    let (status, _) = o.prospect(&plain, &second, DESTINATION).await;
    assert_eq!(status, StatusCode::CREATED);
    let adopted = o.enrollment(&plain).await;
    assert_eq!(
        (&adopted["ad_id"], &adopted["revision"]),
        (&second["id"], &json!(2))
    );
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_audit WHERE action='enrollment.variant'")
            .await,
        1
    );
    assert_eq!(
        code(&o.prospect(&plain, &ad, DESTINATION).await),
        (StatusCode::CONFLICT, Some("variant_conflict"))
    );
    // The catalog lists prospect links with their profile and ordinary links without.
    let (status, listed) =
        o.w.user("GET", &format!("/v1/links/{}", id(&link)), None)
            .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["profile_id"], org["id"]);
    let (_, ordinary) =
        o.w.user("GET", &format!("/v1/links/{}", id(&o.w.c.link)), None)
            .await;
    assert_eq!(ordinary["profile_id"], Value::Null);
    o.close().await;
}

#[tokio::test]
async fn attribution_prospect_links_redirects_track_only_when_on() {
    let o = Out::new().await;
    o.enable().await;
    let org = o.w.org("acme-corp.com").await;
    let (_, link) = o.prospect(&org, &o.w.c.ad, DESTINATION).await;
    o.age(&link, 600).await;
    let code_ = link["code"].as_str().unwrap();
    let clicks = "SELECT count(*) FROM attribution_clicks";
    // On: the click and its activity together.
    let r = o.click(code_, &[]).await;
    assert_eq!(r.status, StatusCode::FOUND);
    assert!(!r.headers.contains_key("set-cookie"));
    let location = r.headers["location"].to_str().unwrap();
    let click = location.split("ob_click=").nth(1).unwrap();
    assert_eq!(o.count(clicks).await, 1);
    let recorded = o.clicked().await;
    assert_eq!(recorded.len(), 1);
    let clicked_at: String = sqlx::query_scalar(
        "SELECT to_jsonb(clicked_at)#>>'{}' FROM attribution_clicks WHERE id=$1::uuid",
    )
    .bind(click)
    .fetch_one(o.pool())
    .await
    .unwrap();
    assert_eq!(
        recorded[0],
        json!({"key":format!("click:{click}"),"campaign_id":o.w.c.campaign["id"],"ad_id":o.w.c.ad["id"],"actor_kind":"service","actor_id":link["id"],"properties":{"link_id":link["id"],"scanner_suspected":false,"scanner_rule":1},"occurred_at":clicked_at})
    );
    // Bot and prefetch clicks are stored without an activity.
    o.click(
        code_,
        &[("user-agent", "Mozilla/5.0 (compatible; Googlebot/2.1)")],
    )
    .await;
    o.click(code_, &[("sec-purpose", "prefetch")]).await;
    assert_eq!(o.count(clicks).await, 3);
    assert_eq!(o.clicked().await.len(), 1);
    // A disabled type: the click is stored, the activity is not.
    o.patch_reserved(json!({"enabled":false})).await;
    assert_eq!(o.click(code_, &[]).await.status, StatusCode::FOUND);
    assert_eq!((o.count(clicks).await, o.clicked().await.len()), (4, 1));
    o.patch_reserved(json!({"enabled":true})).await;
    // An activity failure rolls back to the savepoint and still redirects.
    sqlx::query("ALTER TABLE attribution_activities ADD CONSTRAINT reject_fixture CHECK (type_name<>'link.clicked') NOT VALID")
        .execute(o.pool())
        .await
        .unwrap();
    let failed = o.click(code_, &[]).await;
    assert_eq!(failed.status, StatusCode::FOUND);
    assert!(
        failed.headers["location"]
            .to_str()
            .unwrap()
            .contains("ob_click=")
    );
    assert_eq!((o.count(clicks).await, o.clicked().await.len()), (5, 1));
    sqlx::query("ALTER TABLE attribution_activities DROP CONSTRAINT reject_fixture")
        .execute(o.pool())
        .await
        .unwrap();
    // Off: a plain redirect that stores nothing; HEAD stores nothing either way.
    o.setting(false, false).await;
    let untracked = o.click(code_, &[]).await;
    assert_eq!(untracked.status, StatusCode::FOUND);
    assert_eq!(untracked.headers["location"], DESTINATION);
    assert!(!untracked.headers.contains_key("set-cookie"));
    let head = raw(o.app(), public(code_, "HEAD")).await;
    assert_eq!(head.status, StatusCode::NO_CONTENT);
    assert_eq!((o.count(clicks).await, o.clicked().await.len()), (5, 1));
    // Ordinary links are unaffected by the setting.
    let ordinary = o.click(o.w.c.code(), &[]).await;
    assert!(
        ordinary.headers["location"]
            .to_str()
            .unwrap()
            .contains("ob_click=")
    );
    assert_eq!(o.count(clicks).await, 6);
    o.close().await;
}

#[tokio::test]
async fn attribution_prospect_links_scanner_rule_boundaries_and_stage_movement() {
    let o = Out::new().await;
    o.funnel().await;
    o.enable().await;
    let r = o.patch_reserved(json!({"stage":"replied"})).await;
    assert_eq!(r.0, StatusCode::OK, "{}", r.1);
    // Each case on its own organization, so sibling clicks do not interfere.
    let mut case = 0;
    let mut run = |age: i64, sibling: Option<i64>| {
        case += 1;
        let o = &o;
        async move {
            let org = o.w.org(&format!("case{case}-corp.com")).await;
            let (_, link) = o.prospect(&org, &o.w.c.ad, DESTINATION).await;
            o.age(&link, age).await;
            if let Some(seconds) = sibling {
                let (_, other) = o
                    .prospect(&org, &o.w.c.ad, "https://shop.merchant.com/sibling")
                    .await;
                o.age(&other, 3600).await;
                o.click(other["code"].as_str().unwrap(), &[("user-agent", "curl/8")])
                    .await;
                sqlx::query("UPDATE attribution_clicks SET clicked_at=clock_timestamp()-make_interval(secs=>$2) WHERE link_id=$1::uuid")
                    .bind(id(&other))
                    .bind(seconds as f64)
                    .execute(o.pool())
                    .await
                    .unwrap();
            }
            let r = o.click(link["code"].as_str().unwrap(), &[]).await;
            assert_eq!(r.status, StatusCode::FOUND);
            let suspected: bool = sqlx::query_scalar(
                "SELECT (properties->>'scanner_suspected')::boolean FROM attribution_activities WHERE type_name='link.clicked' AND properties->>'link_id'=$1",
            )
            .bind(id(&link))
            .fetch_one(o.pool())
            .await
            .unwrap();
            (suspected, o.enrollment(&org).await["stage"].clone())
        }
    };
    let replied = json!("replied");
    assert_eq!(
        run(110, None).await,
        (true, Value::Null),
        "well inside 120 s"
    );
    assert_eq!(
        run(119, None).await,
        (true, Value::Null),
        "119 s after creation"
    );
    assert_eq!(
        run(121, None).await,
        (false, replied.clone()),
        "121 s after creation"
    );
    assert_eq!(
        run(600, Some(4)).await,
        (true, Value::Null),
        "a sibling clicked 4 s ago, even a bot click"
    );
    assert_eq!(
        run(600, Some(6)).await,
        (false, replied),
        "a sibling 6 s ago"
    );
    o.close().await;
}

#[tokio::test]
async fn attribution_prospect_links_competing_clicks_each_tracked() {
    let o = Out::new().await;
    o.enable().await;
    let org = o.w.org("acme-corp.com").await;
    let (_, link) = o.prospect(&org, &o.w.c.ad, DESTINATION).await;
    o.age(&link, 600).await;
    let code_ = link["code"].as_str().unwrap();
    let results = join_all(
        (0..8)
            .map(|_| async {
                let r = o.click(code_, &[]).await;
                (r.status, Value::Null)
            })
            .collect(),
    )
    .await;
    assert!(
        results.iter().all(|r| r.0 == StatusCode::FOUND),
        "{results:?}"
    );
    assert_eq!(o.count("SELECT count(*) FROM attribution_clicks").await, 8);
    assert_eq!(
        o.count("SELECT count(DISTINCT activity_key) FROM attribution_activities WHERE type_name='link.clicked'")
            .await,
        8
    );
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_clicks k WHERE NOT EXISTS(SELECT 1 FROM attribution_activities a WHERE a.activity_key='click:'||k.id::text)")
            .await,
        0
    );
    o.close().await;
}

#[tokio::test]
async fn attribution_prospect_links_setting_off_during_clicks_is_all_or_nothing() {
    let o = Out::new().await;
    let org = o.w.org("acme-corp.com").await;
    for round in 0..4 {
        o.enable().await;
        let (_, link) = o
            .prospect(
                &org,
                &o.w.c.ad,
                &format!("https://shop.merchant.com/r{round}"),
            )
            .await;
        o.age(&link, 600).await;
        let code_ = link["code"].as_str().unwrap().to_owned();
        let before = o.count("SELECT count(*) FROM attribution_clicks").await;
        let mut tasks: Vec<Task> = Vec::new();
        for i in 0..7 {
            let code_ = code_.clone();
            let o = &o;
            if i == round + 1 {
                tasks.push(Box::pin(async move { o.setting(false, false).await }));
            }
            tasks.push(Box::pin(async move {
                let r = o.click(&code_, &[]).await;
                (
                    r.status,
                    json!(
                        r.headers["location"]
                            .to_str()
                            .unwrap()
                            .contains("ob_click=")
                    ),
                )
            }));
        }
        let results = join_all(tasks).await;
        let tracked = results.iter().filter(|r| r.1 == json!(true)).count() as i64;
        assert!(
            results
                .iter()
                .all(|r| r.0 == StatusCode::FOUND || r.0 == StatusCode::OK),
            "{results:?}"
        );
        let stored = o.count("SELECT count(*) FROM attribution_clicks").await - before;
        assert_eq!(
            stored, tracked,
            "a click with ob_click is exactly a stored click"
        );
        assert_eq!(
            o.count("SELECT count(*) FROM attribution_clicks k WHERE NOT EXISTS(SELECT 1 FROM attribution_activities a WHERE a.activity_key='click:'||k.id::text)")
                .await,
            0,
            "every stored click has its activity"
        );
    }
    o.close().await;
}
