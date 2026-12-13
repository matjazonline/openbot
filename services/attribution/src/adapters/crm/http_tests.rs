//! Customer records over the production router, real sessions, keys and PostgreSQL.
use super::*;
use crate::adapters::crm::postgres as crm;
use crate::application::crm::profiles::{Identifier, IdentifierKind, ResolveRequest};
use crate::application::setup::StoreId;
use serde_json::{Value, json};

pub(crate) struct Crm {
    pub(crate) c: Catalog,
    /// profiles:read + profiles:write key for the fixture store.
    pub(crate) key: String,
}

pub(crate) async fn send(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let r = app.clone().oneshot(request).await.unwrap();
    let code = r.status();
    let bytes = axum::body::to_bytes(r.into_body(), 4 * 1024 * 1024)
        .await
        .unwrap();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({"raw": String::from_utf8_lossy(&bytes)}))
    };
    (code, value)
}

/// Runs request futures concurrently on this task and returns results in order.
pub(crate) async fn join_all<F: std::future::Future<Output = (StatusCode, Value)>>(
    tasks: Vec<F>,
) -> Vec<(StatusCode, Value)> {
    let mut pinned: Vec<std::pin::Pin<Box<F>>> = tasks.into_iter().map(Box::pin).collect();
    let mut out: Vec<Option<(StatusCode, Value)>> = (0..pinned.len()).map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (i, task) in pinned.iter_mut().enumerate() {
            if out[i].is_none() {
                match task.as_mut().poll(cx) {
                    std::task::Poll::Ready(v) => out[i] = Some(v),
                    std::task::Poll::Pending => pending = true,
                }
            }
        }
        if pending {
            std::task::Poll::Pending
        } else {
            std::task::Poll::Ready(())
        }
    })
    .await;
    out.into_iter().map(Option::unwrap).collect()
}

impl Crm {
    pub(crate) async fn new() -> Self {
        let c = Catalog::new().await;
        let key = Self::issue(&c, &c.store["id"], &["profiles:read", "profiles:write"]).await;
        Self { c, key }
    }
    pub(crate) async fn issue(c: &Catalog, store: &Value, scopes: &[&str]) -> String {
        change(
            &c.f,
            "POST",
            "/v1/credentials",
            json!({"store_id":store,"label":"CRM","scopes":scopes,"expires_at":null}),
        )
        .await["secret"]
            .as_str()
            .unwrap()
            .to_owned()
    }
    pub(crate) fn store(&self) -> &Value {
        &self.c.store["id"]
    }
    pub(crate) fn store_id(&self) -> StoreId {
        StoreId(Uuid::parse_str(self.store().as_str().unwrap()).unwrap())
    }
    pub(crate) fn pool(&self) -> &sqlx::PgPool {
        &self.c.f._database.pool
    }
    /// A signed-in user request; writes carry Origin and the CSRF token.
    pub(crate) async fn user(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let f = &self.c.f;
        let mut builder = f
            .request(path)
            .method(method)
            .header("x-company-id", f.upstream.company.0.to_string());
        if method != "GET" {
            builder = builder
                .header(
                    "origin",
                    f.setup
                        .identity
                        .config
                        .public_origin
                        .origin()
                        .ascii_serialization(),
                )
                .header("x-csrf-token", &f.csrf);
        }
        let body = body.map_or(Body::empty(), |b| Body::from(b.to_string()));
        send(&f.app, builder.body(body).unwrap()).await
    }
    pub(crate) async fn key(
        &self,
        key: &str,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let body = body.map_or(Body::empty(), |b| Body::from(b.to_string()));
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {key}"))
            .header("content-type", "application/json")
            .body(body)
            .unwrap();
        send(&self.c.f.app, request).await
    }
    pub(crate) async fn resolve(&self, body: Value) -> (StatusCode, Value) {
        self.key(&self.key, "POST", "/v1/profiles/resolve", Some(body))
            .await
    }
    pub(crate) async fn org(&self, domain: &str) -> Value {
        let (code, body) = self
            .resolve(json!({"identifiers":[{"kind":"domain","value":domain}],"kind":"organization","display_name":domain}))
            .await;
        assert!(code.is_success(), "{code} {body}");
        body
    }
    pub(crate) async fn person(&self, email: &str) -> Value {
        let (code, body) = self
            .resolve(json!({"identifiers":[{"kind":"email","value":email}],"kind":"person"}))
            .await;
        assert!(code.is_success(), "{code} {body}");
        body
    }
    pub(crate) async fn count(&self, table: &str) -> i64 {
        sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
            .fetch_one(self.pool())
            .await
            .unwrap()
    }
    pub(crate) async fn second_store(&self) -> Value {
        change(
            &self.c.f,
            "POST",
            "/v1/stores",
            json!({"name":"Second","timezone":"UTC"}),
        )
        .await
    }
}

pub(crate) fn profile_path(id: &Value) -> String {
    format!("/v1/profiles/{}", id.as_str().unwrap())
}

#[tokio::test]
async fn attribution_profiles_schema_constraints_hold_in_postgres() {
    let w = Crm::new().await;
    let pool = w.pool();
    let company = w.c.f.upstream.company.0;
    let store = w.store_id().0;
    // A second company with its own store, created directly.
    let other_company = Uuid::new_v4();
    let other_store = Uuid::new_v4();
    sqlx::query("INSERT INTO attribution_tenants(company_id,version,state,changed_at) VALUES($1,1,'active',clock_timestamp())")
        .bind(other_company).execute(pool).await.unwrap();
    sqlx::query(
        "INSERT INTO attribution_stores(id,company_id,name,timezone) VALUES($1,$2,'Other','UTC')",
    )
    .bind(other_store)
    .bind(other_company)
    .execute(pool)
    .await
    .unwrap();
    let insert = |id: Uuid,
                  company: Uuid,
                  store: Uuid,
                  kind: &'static str,
                  org: Option<Uuid>,
                  attributes: Value| {
        sqlx::query("INSERT INTO attribution_profiles(id,company_id,store_id,kind,display_name,organization_id,attributes) VALUES($1,$2,$3,$4,'Name',$5,$6)")
            .bind(id).bind(company).bind(store).bind(kind).bind(org).bind(attributes)
            .execute(pool)
    };
    let org = Uuid::new_v4();
    insert(org, company, store, "organization", None, json!({}))
        .await
        .unwrap();
    // Foreign store under this company, and this store under a foreign company.
    assert!(
        insert(
            Uuid::new_v4(),
            company,
            other_store,
            "person",
            None,
            json!({})
        )
        .await
        .is_err()
    );
    assert!(
        insert(
            Uuid::new_v4(),
            other_company,
            store,
            "person",
            None,
            json!({})
        )
        .await
        .is_err()
    );
    // Non-object and oversized attributes (sized as PostgreSQL renders jsonb).
    assert!(
        insert(Uuid::new_v4(), company, store, "person", None, json!([1]))
            .await
            .is_err()
    );
    let big: serde_json::Map<String, Value> = (0..20)
        .map(|i| (format!("k{i}"), json!("x".repeat(900))))
        .collect();
    assert!(
        insert(
            Uuid::new_v4(),
            company,
            store,
            "person",
            None,
            Value::Object(big)
        )
        .await
        .is_err()
    );
    // An organization never belongs to an organization; a person links within its store only.
    assert!(
        insert(
            Uuid::new_v4(),
            company,
            store,
            "organization",
            Some(org),
            json!({})
        )
        .await
        .is_err()
    );
    let other_org = Uuid::new_v4();
    insert(
        other_org,
        other_company,
        other_store,
        "organization",
        None,
        json!({}),
    )
    .await
    .unwrap();
    assert!(
        insert(
            Uuid::new_v4(),
            company,
            store,
            "person",
            Some(other_org),
            json!({})
        )
        .await
        .is_err()
    );
    let person = Uuid::new_v4();
    insert(person, company, store, "person", Some(org), json!({}))
        .await
        .unwrap();
    // One identifier, one profile.
    let identify = |profile: Uuid, value: &'static str| {
        sqlx::query("INSERT INTO attribution_profile_identifiers(company_id,store_id,profile_id,kind,value) VALUES($1,$2,$3,'email',$4)")
            .bind(company).bind(store).bind(profile).bind(value).execute(pool)
    };
    identify(person, "ana@bistro-ana.si").await.unwrap();
    let duplicate = identify(org, "ana@bistro-ana.si").await.unwrap_err();
    assert!(duplicate.as_database_error().unwrap().is_unique_violation());
    let domain: Option<String> = sqlx::query_scalar(
        "SELECT email_domain FROM attribution_profile_identifiers WHERE profile_id=$1",
    )
    .bind(person)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(domain.as_deref(), Some("bistro-ana.si"));
    // Suppressions have no profile reference and the reason list is closed.
    let suppress = |reason: &'static str| {
        sqlx::query("INSERT INTO attribution_suppressions(id,company_id,store_id,kind,value,reason,actor_kind,actor_id) VALUES(gen_random_uuid(),$1,$2,'email','x@shop.com',$3,'user',gen_random_uuid())")
            .bind(company).bind(store).bind(reason).execute(pool)
    };
    assert!(suppress("annoyed").await.is_err());
    suppress("asked").await.unwrap();
    assert!(
        suppress("bounced")
            .await
            .unwrap_err()
            .as_database_error()
            .unwrap()
            .is_unique_violation()
    );
    w.c.f.close().await;
}

#[tokio::test]
async fn attribution_profiles_scopes_issue_all_nine_and_admin_page_lists_them() {
    let w = Crm::new().await;
    let all = [
        "conversions:write",
        "checkouts:write",
        "links:read",
        "links:write",
        "analytics:read",
        "profiles:read",
        "profiles:write",
        "activities:write",
        "definitions:write",
    ];
    Crm::issue(&w.c, w.store(), &all).await;
    let (code, _) = response(
        &w.c.f.app,
        write(
            &w.c.f,
            "POST",
            "/v1/credentials",
            &json!({"store_id":w.store(),"label":"Duplicate","scopes":["profiles:read","profiles:read"],"expires_at":null}),
            Uuid::new_v4(),
            &Utc::now().to_rfc3339(),
        ),
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    let page = include_str!("../../../assets/setup.html");
    for scope in all {
        assert!(page.contains(&format!("value=\"{scope}\"")), "{scope}");
    }
    w.c.f.close().await;
}

#[tokio::test]
async fn attribution_profiles_resolve_creates_matches_adds_and_refuses_joins() {
    let w = Crm::new().await;
    let (code, created) = w
        .resolve(json!({"identifiers":[{"kind":"domain","value":"Bistro-Ana.SI"},{"kind":"external","value":"google_place:ChIJ1"}],"kind":"organization","display_name":" Bistro Ana ","attributes":{"city":"Ljubljana"}}))
        .await;
    assert_eq!(code, StatusCode::CREATED, "{created}");
    assert_eq!(created["display_name"], "Bistro Ana");
    assert_eq!(created["contact_status"], "allowed");
    assert_eq!(created["identifiers"].as_array().unwrap().len(), 2);
    let audits = w.count("attribution_audit").await;
    // A pure match changes nothing and writes no audit row.
    let (code, matched) = w
        .resolve(json!({"identifiers":[{"kind":"domain","value":"bistro-ana.si"}]}))
        .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(matched["id"], created["id"]);
    assert_eq!(w.count("attribution_audit").await, audits);
    // A match with a new identifier adds it.
    let (code, added) = w
        .resolve(json!({"identifiers":[{"kind":"domain","value":"bistro-ana.si"},{"kind":"email","value":"info@bistro-ana.si"}]}))
        .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(added["identifiers"].as_array().unwrap().len(), 3);
    assert_eq!(w.count("attribution_audit").await, audits + 1);
    // Two different profiles are never joined.
    let other = w.person("ana@shop.com").await;
    let before = w.count("attribution_profile_identifiers").await;
    let (code, body) = w
        .resolve(json!({"identifiers":[{"kind":"email","value":"ana@shop.com"},{"kind":"domain","value":"bistro-ana.si"},{"kind":"phone","value":"+38612345678"}]}))
        .await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert_eq!(body["code"], "identifier_conflict");
    let mut ids: Vec<String> = body["profile_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    let mut expected = vec![
        created["id"].as_str().unwrap().to_owned(),
        other["id"].as_str().unwrap().to_owned(),
    ];
    expected.sort();
    assert_eq!(ids, expected);
    assert_eq!(w.count("attribution_profile_identifiers").await, before);
    // Creation needs a kind; a person may belong to an organization only.
    let (code, body) = w
        .resolve(json!({"identifiers":[{"kind":"email","value":"new@shop.com"}]}))
        .await;
    assert_eq!(
        (code, body["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("kind_required"))
    );
    let (code, member) = w
        .resolve(json!({"identifiers":[{"kind":"email","value":"chef@bistro-ana.si"}],"kind":"person","organization_id":created["id"]}))
        .await;
    assert_eq!(code, StatusCode::CREATED, "{member}");
    assert_eq!(member["organization_id"], created["id"]);
    for body in [
        json!({"identifiers":[{"kind":"email","value":"x@bistro-ana.si"}],"kind":"person","organization_id":other["id"]}),
        json!({"identifiers":[{"kind":"email","value":"x@bistro-ana.si"}],"kind":"organization","organization_id":created["id"]}),
    ] {
        let (code, body) = w.resolve(body).await;
        assert_eq!(
            (code, body["code"].as_str()),
            (StatusCode::BAD_REQUEST, Some("organization_invalid"))
        );
    }
    // Secret-shaped and malformed identifiers are refused before SQL.
    let (code, body) = w
        .resolve(json!({"identifiers":[{"kind":"external","value":"stripe:sk_live_abc"}],"kind":"person"}))
        .await;
    assert_eq!(
        (code, body["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("identifier_invalid"))
    );
    // Without a display name, the first identifier names the profile, cut to 200.
    let long = format!("crm:{}", "x".repeat(200));
    let (code, body) = w
        .resolve(json!({"identifiers":[{"kind":"external","value":long}],"kind":"person"}))
        .await;
    assert_eq!(code, StatusCode::CREATED, "{body}");
    assert_eq!(body["display_name"], long[..200]);
    // At most 32 identifiers per profile (3 so far).
    let batch = |chunk: usize| -> Vec<Value> {
        (0..7)
            .map(|i| json!({"kind":"external","value":format!("ref:{chunk}-{i}")}))
            .chain([json!({"kind":"domain","value":"bistro-ana.si"})])
            .collect()
    };
    for chunk in 0..4 {
        let (code, body) = w.resolve(json!({ "identifiers": batch(chunk) })).await;
        assert_eq!(code, StatusCode::OK, "{body}");
    }
    let (code, body) = w.resolve(json!({ "identifiers": batch(9) })).await;
    assert_eq!(
        (code, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("identifier_limit"))
    );
    w.c.f.close().await;
}

#[tokio::test]
async fn attribution_profiles_resolve_competing_writers_end_with_one_profile() {
    let w = Crm::new().await;
    // Eight competing resolves of one new identifier.
    let tasks: Vec<_> = (0..8)
        .map(|_| {
            w.resolve(
                json!({"identifiers":[{"kind":"domain","value":"race.si"}],"kind":"organization"}),
            )
        })
        .collect();
    let results = join_all(tasks).await;
    let ids: std::collections::BTreeSet<_> = results
        .iter()
        .map(|(c, b)| {
            assert!(c.is_success(), "{c} {b}");
            b["id"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(ids.len(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|(c, _)| *c == StatusCode::CREATED)
            .count(),
        1
    );
    assert_eq!(w.count("attribution_profiles").await, 1);
    // Eight competing resolves of overlapping sets that share one identifier.
    let tasks: Vec<_> = (0..8)
        .map(|i| w.resolve(json!({"identifiers":[{"kind":"email","value":"shared@shop.com"},{"kind":"email","value":format!("own{i}@shop.com")}],"kind":"person"})))
        .collect();
    let results = join_all(tasks).await;
    let ids: std::collections::BTreeSet<_> = results
        .iter()
        .map(|(c, b)| {
            assert!(c.is_success(), "{c} {b}");
            b["id"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(ids.len(), 1);
    assert_eq!(w.count("attribution_profiles").await, 2);
    let profile = Uuid::parse_str(ids.iter().next().unwrap()).unwrap();
    let identifiers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM attribution_profile_identifiers WHERE profile_id=$1",
    )
    .bind(profile)
    .fetch_one(w.pool())
    .await
    .unwrap();
    assert_eq!(identifiers, 9, "no identifier is lost");
    w.c.f.close().await;
}

/// Inserts a competing profile owning `value` from another connection, committed.
async fn competitor(pool: &sqlx::PgPool, company: Uuid, store: Uuid, value: &str) -> Uuid {
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO attribution_profiles(id,company_id,store_id,kind,display_name) VALUES($1,$2,$3,'person','Competitor')")
        .bind(id).bind(company).bind(store).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO attribution_profile_identifiers(company_id,store_id,profile_id,kind,value) VALUES($1,$2,$3,'email',$4)")
        .bind(company).bind(store).bind(id).bind(value).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    id
}

fn request(emails: &[&str]) -> ResolveRequest {
    ResolveRequest {
        store_id: None,
        identifiers: emails
            .iter()
            .map(|e| Identifier {
                kind: IdentifierKind::Email,
                value: (*e).to_owned(),
            })
            .collect(),
        kind: Some(crate::application::crm::profiles::ProfileKind::Person),
        display_name: None,
        organization_id: None,
        attributes: None,
    }
    .normalize()
    .unwrap()
}

#[tokio::test]
async fn attribution_profiles_resolve_lost_insert_retries_from_savepoint() {
    let w = Crm::new().await;
    let company = w.c.f.upstream.company;
    let store = w.store_id();
    let pool = w.pool().clone();
    // A harness transaction without the tenant lock, so a competitor can commit
    // between this writer's lookup and its insert.
    let mut tx = pool.begin().await.unwrap();
    let mut winner = None;
    let req = request(&["lost@shop.com"]);
    let result = crm::resolve_core(&mut tx, company, store, &req, async || {
        if winner.is_none() {
            winner = Some(competitor(&pool, company.0, store.0, "lost@shop.com").await);
        }
    })
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        result,
        (winner.unwrap(), false, false),
        "the retry returns the winner"
    );
    assert_eq!(
        w.count("attribution_profiles").await,
        1,
        "the lost attempt left no orphan profile"
    );
    assert_eq!(w.count("attribution_profile_identifiers").await, 1);
    w.c.f.close().await;
}

#[tokio::test]
async fn attribution_profiles_resolve_lost_insert_twice_is_unavailable() {
    let w = Crm::new().await;
    let company = w.c.f.upstream.company;
    let store = w.store_id();
    let pool = w.pool().clone();
    let mut tx = pool.begin().await.unwrap();
    let mut calls = 0;
    let req = request(&["first@shop.com", "second@shop.com"]);
    let result = crm::resolve_core(&mut tx, company, store, &req, async || {
        calls += 1;
        let value = if calls == 1 {
            "first@shop.com"
        } else {
            "second@shop.com"
        };
        competitor(&pool, company.0, store.0, value).await;
    })
    .await;
    assert_eq!(
        result.unwrap_err(),
        crate::application::crm::Error::Failure(Failure::Unavailable)
    );
    tx.rollback().await.unwrap();
    assert_eq!(calls, 2);
    assert_eq!(
        w.count("attribution_profiles").await,
        2,
        "only the two competitors exist"
    );
    w.c.f.close().await;
}

#[tokio::test]
async fn attribution_profiles_read_update_attributes_and_stale_revision() {
    let w = Crm::new().await;
    let org = w.org("bistro-ana.si").await;
    let id = org["id"].as_str().unwrap();
    let path = profile_path(&org["id"]);
    let (code, body) = w
        .key(&w.key, "PATCH", &path, Some(json!({"revision":1,"attributes":{"city":"Ljubljana","website_score":42,"langs":["sl"]}})))
        .await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert_eq!(body["revision"], 2);
    let (code, body) = w
        .key(
            &w.key,
            "PATCH",
            &path,
            Some(json!({"revision":1,"display_name":"Late"})),
        )
        .await;
    assert_eq!(
        (code, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("stale_revision"))
    );
    let (code, body) = w
        .key(
            &w.key,
            "PATCH",
            &path,
            Some(json!({"revision":2,"attributes":{"city":null,"industry":"food"}})),
        )
        .await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(
        body["attributes"],
        json!({"website_score":42,"langs":["sl"],"industry":"food"})
    );
    for (patch, expected) in [
        (
            json!({"revision":3,"attributes":{"note":"a\u{0}b"}}),
            "attributes_invalid",
        ),
        (
            json!({"revision":3,"attributes":{"Bad":1}}),
            "attributes_invalid",
        ),
        (json!({"revision":3,"kind":"person"}), "body_invalid"),
        (
            json!({"revision":3,"organization_id":Uuid::new_v4()}),
            "organization_invalid",
        ),
    ] {
        let (code, body) = w.key(&w.key, "PATCH", &path, Some(patch)).await;
        assert_eq!(
            (code, body["code"].as_str()),
            (StatusCode::BAD_REQUEST, Some(expected))
        );
    }
    // 1e300 is 5 bytes as JSON but ~300 as stored; the database measures it.
    let wide: serde_json::Map<String, Value> = (0..60)
        .map(|i| (format!("n{i}"), serde_json::from_str("1e300").unwrap()))
        .collect();
    let (code, body) = w
        .key(
            &w.key,
            "PATCH",
            &path,
            Some(json!({"revision":3,"attributes":wide})),
        )
        .await;
    assert_eq!(
        (code, body["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("attributes_too_large"))
    );
    let (code, read) = w.key(&w.key, "GET", &path, None).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(read["revision"], 3);
    // A person joins and leaves an organization; organizations cannot.
    let person = w.person("chef@bistro-ana.si").await;
    let ppath = profile_path(&person["id"]);
    let (code, body) = w
        .key(
            &w.key,
            "PATCH",
            &ppath,
            Some(json!({"revision":1,"organization_id":id})),
        )
        .await;
    assert_eq!(
        (code, &body["organization_id"]),
        (StatusCode::OK, &json!(id))
    );
    let (code, body) = w
        .key(
            &w.key,
            "PATCH",
            &ppath,
            Some(json!({"revision":2,"organization_id":null})),
        )
        .await;
    assert_eq!(
        (code, &body["organization_id"]),
        (StatusCode::OK, &Value::Null)
    );
    w.c.f.close().await;
}

#[tokio::test]
async fn attribution_profiles_tags_are_idempotent_bounded_and_listed() {
    let w = Crm::new().await;
    let org = w.org("bistro-ana.si").await;
    let base = format!("{}/tags", profile_path(&org["id"]));
    let audits = w.count("attribution_audit").await;
    for _ in 0..2 {
        let (code, _) = w
            .key(&w.key, "PUT", &format!("{base}/no-booking"), None)
            .await;
        assert_eq!(code, StatusCode::NO_CONTENT);
    }
    assert_eq!(w.count("attribution_profile_tags").await, 1);
    assert_eq!(w.count("attribution_audit").await, audits + 1);
    for _ in 0..2 {
        let (code, _) = w
            .key(&w.key, "DELETE", &format!("{base}/no-booking"), None)
            .await;
        assert_eq!(code, StatusCode::NO_CONTENT);
    }
    assert_eq!(w.count("attribution_profile_tags").await, 0);
    assert_eq!(w.count("attribution_audit").await, audits + 2);
    let (code, body) = w
        .key(&w.key, "PUT", &format!("{base}/No%20Booking"), None)
        .await;
    assert_eq!(
        (code, body["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("tag_invalid"))
    );
    for i in 0..64 {
        let (code, _) = w.key(&w.key, "PUT", &format!("{base}/t{i:02}"), None).await;
        assert_eq!(code, StatusCode::NO_CONTENT);
    }
    let (code, body) = w
        .key(&w.key, "PUT", &format!("{base}/one-more"), None)
        .await;
    assert_eq!(
        (code, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("tag_limit"))
    );
    let other = w.person("a@shop.com").await;
    let (code, _) = w
        .key(
            &w.key,
            "PUT",
            &format!("{}/tags/t00", profile_path(&other["id"])),
            None,
        )
        .await;
    assert_eq!(code, StatusCode::NO_CONTENT);
    // Distinct tags with counts, paged by tag text.
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let path = match &cursor {
            Some(c) => format!("/v1/tags?limit=30&cursor={c}"),
            None => "/v1/tags?limit=30".into(),
        };
        let (code, body) = w.key(&w.key, "GET", &path, None).await;
        assert_eq!(code, StatusCode::OK, "{body}");
        for item in body["items"].as_array().unwrap() {
            seen.push((
                item["tag"].as_str().unwrap().to_owned(),
                item["profiles"].as_i64().unwrap(),
            ));
        }
        match body["next_cursor"].as_str() {
            Some(c) => cursor = Some(c.to_owned()),
            None => break,
        }
    }
    assert_eq!(seen.len(), 64);
    assert_eq!(seen[0], ("t00".to_owned(), 2));
    w.c.f.close().await;
}

#[tokio::test]
async fn attribution_profiles_list_pages_filters_and_binds_cursors() {
    let w = Crm::new().await;
    let org = w.org("bistro-ana.si").await;
    for i in 0..4 {
        w.person(&format!("p{i}@shop.com")).await;
    }
    w.key(
        &w.key,
        "PUT",
        &format!("{}/tags/vip", profile_path(&org["id"])),
        None,
    )
    .await;
    let mut seen = std::collections::BTreeSet::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    loop {
        let path = match &cursor {
            Some(c) => format!("/v1/profiles?limit=2&cursor={c}"),
            None => "/v1/profiles?limit=2".into(),
        };
        let (code, body) = w.key(&w.key, "GET", &path, None).await;
        assert_eq!(code, StatusCode::OK, "{body}");
        pages += 1;
        for item in body["items"].as_array().unwrap() {
            assert!(seen.insert(item["id"].as_str().unwrap().to_owned()));
        }
        match body["next_cursor"].as_str() {
            Some(c) => cursor = Some(c.to_owned()),
            None => break,
        }
    }
    assert_eq!((seen.len(), pages), (5, 3));
    let (_, first) = w.key(&w.key, "GET", "/v1/profiles?limit=1", None).await;
    let c = first["next_cursor"].as_str().unwrap();
    let (code, body) = w
        .key(
            &w.key,
            "GET",
            &format!("/v1/profiles?limit=1&kind=person&cursor={c}"),
            None,
        )
        .await;
    assert_eq!(
        (code, body["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("cursor_invalid"))
    );
    let (_, body) = w.key(&w.key, "GET", "/v1/profiles?tag=vip", None).await;
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    let (_, body) = w.key(&w.key, "GET", "/v1/profiles?kind=person", None).await;
    assert_eq!(body["items"].as_array().unwrap().len(), 4);
    let (_, body) = w
        .key(
            &w.key,
            "GET",
            "/v1/profiles?identifier_kind=email&identifier=P2%40Shop.com",
            None,
        )
        .await;
    assert_eq!(body["items"][0]["identifiers"][0]["value"], "p2@shop.com");
    // Cursors bind a digest of the filters, so the longest filters stay within 512.
    let long_tag = "t".repeat(64);
    for i in 0..2 {
        let p = w.person(&format!("long{i}@shop.com")).await;
        w.key(
            &w.key,
            "PUT",
            &format!("{}/tags/{long_tag}", profile_path(&p["id"])),
            None,
        )
        .await;
    }
    let path = format!(
        "/v1/profiles?limit=1&kind=person&tag={long_tag}&store_id={}",
        w.store().as_str().unwrap()
    );
    let (_, first) = w.key(&w.key, "GET", &path, None).await;
    let c = first["next_cursor"].as_str().unwrap();
    assert!(c.len() <= 512, "{}", c.len());
    let (code, second) = w
        .key(&w.key, "GET", &format!("{path}&cursor={c}"), None)
        .await;
    assert_eq!(code, StatusCode::OK, "{second}");
    assert_ne!(second["items"][0]["id"], first["items"][0]["id"]);
    assert!(second["next_cursor"].is_null());
    for bad in [
        "/v1/profiles?identifier=p2%40shop.com",
        "/v1/profiles?limit=101",
        "/v1/profiles?unknown=1",
    ] {
        assert_eq!(
            w.key(&w.key, "GET", bad, None).await.0,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
    // A signed-in reader sees the same profiles.
    let (code, body) = w.user("GET", "/v1/profiles?limit=100", None).await;
    assert_eq!(
        (code, body["items"].as_array().unwrap().len()),
        (StatusCode::OK, 7)
    );
    w.c.f.close().await;
}

#[tokio::test]
async fn attribution_profiles_denial_per_route_for_roles_and_scopes() {
    let w = Crm::new().await;
    let org = w.org("bistro-ana.si").await;
    let id = org["id"].as_str().unwrap().to_owned();
    let suppression = w
        .key(
            &w.key,
            "POST",
            "/v1/suppressions",
            Some(json!({"kind":"email","value":"x@shop.com","reason":"asked"})),
        )
        .await
        .1;
    let sid = suppression["id"].as_str().unwrap().to_owned();
    let store = w.store().clone();
    let writes: Vec<(&str, String, Option<Value>)> = vec![
        (
            "POST",
            "/v1/profiles/resolve".into(),
            Some(
                json!({"store_id":store,"identifiers":[{"kind":"domain","value":"x.si"}],"kind":"organization"}),
            ),
        ),
        (
            "PATCH",
            format!("/v1/profiles/{id}"),
            Some(json!({"revision":1,"display_name":"X"})),
        ),
        ("PUT", format!("/v1/profiles/{id}/tags/a"), None),
        ("DELETE", format!("/v1/profiles/{id}/tags/a"), None),
        (
            "POST",
            "/v1/suppressions".into(),
            Some(json!({"store_id":store,"kind":"email","value":"y@shop.com","reason":"asked"})),
        ),
    ];
    let reads: Vec<(&str, String, Option<Value>)> = vec![
        ("GET", "/v1/profiles".into(), None),
        ("GET", format!("/v1/profiles/{id}"), None),
        (
            "GET",
            format!("/v1/tags?store_id={}", store.as_str().unwrap()),
            None,
        ),
        (
            "POST",
            "/v1/contactability".into(),
            Some(json!({"store_id":store,"identifiers":[{"kind":"email","value":"x@shop.com"}]})),
        ),
    ];
    let admin: Vec<(&str, String, Option<Value>)> = vec![
        ("GET", "/v1/suppressions".into(), None),
        ("DELETE", format!("/v1/suppressions/{sid}"), None),
    ];
    // A reader may read and check contactability, nothing else.
    w.c.f.upstream.mode.store(3, Ordering::Release);
    for (method, path, body) in writes.iter().chain(&admin) {
        assert_eq!(
            w.user(method, path, body.clone()).await.0,
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }
    for (method, path, body) in &reads {
        assert_eq!(
            w.user(method, path, body.clone()).await.0,
            StatusCode::OK,
            "{method} {path}"
        );
    }
    // A link manager edits records but cannot list or lift do-not-contact entries.
    w.c.f.upstream.mode.store(8, Ordering::Release);
    for (method, path, body) in &admin {
        assert_eq!(
            w.user(method, path, body.clone()).await.0,
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }
    let (code, body) = w
        .user("PUT", &format!("/v1/profiles/{id}/tags/a"), None)
        .await;
    assert_eq!(code, StatusCode::NO_CONTENT, "{body}");
    // CSRF is required on every user POST, contactability included.
    let f = &w.c.f;
    let request = f
        .request("/v1/contactability")
        .method("POST")
        .header("x-company-id", f.upstream.company.0.to_string())
        .body(Body::from(
            json!({"store_id":store,"identifiers":[{"kind":"email","value":"x@shop.com"}]})
                .to_string(),
        ))
        .unwrap();
    assert_eq!(send(&f.app, request).await.0, StatusCode::FORBIDDEN);
    w.c.f.upstream.mode.store(0, Ordering::Release);
    // Keys: a read key cannot write; a links key reaches nothing here; no key
    // lists or lifts do-not-contact entries.
    let reader = Crm::issue(&w.c, &store, &["profiles:read"]).await;
    let links = Crm::issue(&w.c, &store, &["links:read", "links:write"]).await;
    for (method, path, body) in &writes {
        for key in [&reader, &links] {
            assert_eq!(
                w.key(key, method, path, body.clone()).await.0,
                StatusCode::FORBIDDEN,
                "{method} {path}"
            );
        }
    }
    for (method, path, body) in &reads {
        assert_eq!(
            w.key(&reader, method, path, body.clone()).await.0,
            StatusCode::OK,
            "{method} {path}"
        );
        assert_eq!(
            w.key(&links, method, path, body.clone()).await.0,
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }
    for (method, path, body) in &admin {
        assert_eq!(
            w.key(&w.key, method, path, body.clone()).await.0,
            StatusCode::FORBIDDEN,
            "{method} {path}"
        );
    }
    assert_eq!(w.count("attribution_suppressions").await, 1);
    w.c.f.close().await;
}

#[tokio::test]
async fn attribution_profiles_store_scope_keys_and_users_stay_in_their_store() {
    let w = Crm::new().await;
    let org = w.org("bistro-ana.si").await;
    let id = org["id"].as_str().unwrap();
    let second = w.second_store().await;
    let key_b = Crm::issue(&w.c, &second["id"], &["profiles:read", "profiles:write"]).await;
    for (method, path, body) in [
        ("GET", format!("/v1/profiles/{id}"), None),
        (
            "PATCH",
            format!("/v1/profiles/{id}"),
            Some(json!({"revision":1,"display_name":"Stolen"})),
        ),
        ("PUT", format!("/v1/profiles/{id}/tags/x"), None),
    ] {
        assert_eq!(
            w.key(&key_b, method, &path, body).await.0,
            StatusCode::NOT_FOUND,
            "{method} {path}"
        );
    }
    let (_, list) = w.key(&key_b, "GET", "/v1/profiles", None).await;
    assert_eq!(list["items"].as_array().unwrap().len(), 0);
    // A key cannot name another store; the same identifier in store B is a new profile.
    let (code, _) = w
        .key(&key_b, "POST", "/v1/profiles/resolve", Some(json!({"store_id":w.store(),"identifiers":[{"kind":"domain","value":"bistro-ana.si"}]})))
        .await;
    assert_eq!(code, StatusCode::NOT_FOUND);
    let (code, b) = w
        .key(&key_b, "POST", "/v1/profiles/resolve", Some(json!({"identifiers":[{"kind":"domain","value":"bistro-ana.si"}],"kind":"organization"})))
        .await;
    assert_eq!(code, StatusCode::CREATED);
    assert_ne!(b["id"], org["id"]);
    // Users name an existing, enabled store of their company.
    let (code, body) = w
        .user(
            "POST",
            "/v1/profiles/resolve",
            Some(json!({"identifiers":[{"kind":"domain","value":"u.si"}],"kind":"organization"})),
        )
        .await;
    assert_eq!(
        (code, body["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("store_required"))
    );
    let (code, _) = w
        .user("POST", "/v1/profiles/resolve", Some(json!({"store_id":Uuid::new_v4(),"identifiers":[{"kind":"domain","value":"u.si"}],"kind":"organization"})))
        .await;
    assert_eq!(code, StatusCode::NOT_FOUND);
    change(
        &w.c.f,
        "PATCH",
        &format!("/v1/stores/{}", second["id"].as_str().unwrap()),
        json!({"enabled":false}),
    )
    .await;
    let (code, _) = w
        .user("POST", "/v1/profiles/resolve", Some(json!({"store_id":second["id"],"identifiers":[{"kind":"domain","value":"u.si"}],"kind":"organization"})))
        .await;
    assert_eq!(code, StatusCode::FORBIDDEN);
    let (code, body) = w
        .user("POST", "/v1/profiles/resolve", Some(json!({"store_id":w.store(),"identifiers":[{"kind":"domain","value":"u.si"}],"kind":"organization"})))
        .await;
    assert_eq!(code, StatusCode::CREATED, "{body}");
    w.c.f.close().await;
}

#[tokio::test]
async fn attribution_profiles_audit_rows_carry_no_personal_data() {
    let w = Crm::new().await;
    let org = w.org("secret-bistro.si").await;
    let path = profile_path(&org["id"]);
    w.key(
        &w.key,
        "PATCH",
        &path,
        Some(json!({"revision":1,"attributes":{"city":"Hiddenville"}})),
    )
    .await;
    w.key(&w.key, "PUT", &format!("{path}/tags/hidden-tag"), None)
        .await;
    w.key(
        &w.key,
        "POST",
        "/v1/suppressions",
        Some(json!({"kind":"email","value":"hidden@secret-bistro.si","reason":"asked"})),
    )
    .await;
    let rows: Vec<String> =
        sqlx::query_scalar("SELECT row_to_json(a)::text FROM attribution_audit a")
            .fetch_all(w.pool())
            .await
            .unwrap();
    let actions: Vec<String> = sqlx::query_scalar("SELECT action FROM attribution_audit")
        .fetch_all(w.pool())
        .await
        .unwrap();
    for action in [
        "profile.create",
        "profile.update",
        "profile.tag",
        "suppression.create",
    ] {
        assert!(actions.iter().any(|a| a == action), "{action}");
    }
    for row in rows {
        for secret in ["secret-bistro", "Hiddenville", "hidden-tag", "hidden@"] {
            assert!(!row.contains(secret), "{row}");
        }
    }
    w.c.f.close().await;
}

#[tokio::test]
async fn attribution_profiles_lifecycle_deleted_company_refused_and_purged() {
    let w = Crm::new().await;
    let org = w.org("bistro-ana.si").await;
    // More than one maintenance chunk of members referencing one organization.
    sqlx::query("INSERT INTO attribution_profiles(id,company_id,store_id,kind,display_name,organization_id) SELECT gen_random_uuid(),company_id,store_id,'person','Member',id FROM attribution_profiles CROSS JOIN generate_series(1,150)")
        .execute(w.pool()).await.unwrap();
    sqlx::query("INSERT INTO attribution_profile_identifiers(company_id,store_id,profile_id,kind,value) SELECT company_id,store_id,id,'external','m:'||id FROM attribution_profiles WHERE organization_id IS NOT NULL")
        .execute(w.pool()).await.unwrap();
    w.key(
        &w.key,
        "PUT",
        &format!("{}/tags/vip", profile_path(&org["id"])),
        None,
    )
    .await;
    w.key(
        &w.key,
        "POST",
        "/v1/suppressions",
        Some(json!({"kind":"domain","value":"bistro-ana.si","reason":"operator"})),
    )
    .await;
    w.c.f.upstream.mode.store(5, Ordering::Release);
    w.c.f
        .service
        .refresh(w.c.f.upstream.company, None)
        .await
        .unwrap();
    assert_eq!(
        w.user("GET", "/v1/profiles", None).await.0,
        StatusCode::FORBIDDEN
    );
    assert!(
        !w.resolve(json!({"identifiers":[{"kind":"domain","value":"n.si"}],"kind":"organization"}))
            .await
            .0
            .is_success()
    );
    let policy = w.c.f._database.config().retention;
    let mut calls = 0;
    loop {
        calls += 1;
        let p = crate::adapters::retention::batch(w.pool(), w.c.f.upstream.company.0, policy)
            .await
            .unwrap();
        assert!(p.rows <= 100);
        if p.purged {
            break;
        }
        assert!(calls < 40);
    }
    assert!(calls >= 4, "chunks resume: {calls}");
    for table in [
        "attribution_profile_tags",
        "attribution_profile_identifiers",
        "attribution_profiles",
        "attribution_suppressions",
    ] {
        assert_eq!(w.count(table).await, 0, "{table}");
    }
    w.c.f.close().await;
}

#[tokio::test]
async fn attribution_suppressions_entries_domains_contactability_and_removal() {
    let w = Crm::new().await;
    let ana = w.person("ana@shop.com").await;
    let (code, first) = w
        .key(
            &w.key,
            "POST",
            "/v1/suppressions",
            Some(json!({"kind":"email","value":" Ana@Shop.COM ","reason":"asked"})),
        )
        .await;
    assert_eq!(code, StatusCode::CREATED, "{first}");
    assert!(
        first.get("value").is_none(),
        "the writer's response does not echo the address"
    );
    let (code, again) = w
        .key(
            &w.key,
            "POST",
            "/v1/suppressions",
            Some(json!({"kind":"email","value":"ana@shop.com","reason":"bounced"})),
        )
        .await;
    assert_eq!((code, &again["id"]), (StatusCode::OK, &first["id"]));
    let status = async |profile: &Value| {
        w.key(&w.key, "GET", &profile_path(&profile["id"]), None)
            .await
            .1["contact_status"]
            .clone()
    };
    assert_eq!(status(&ana).await, "suppressed");
    // A domain entry covers that domain and email addresses at exactly that domain.
    let bob = w.person("bob@other.si").await;
    let org = w.org("other.si").await;
    let sub = w.person("eve@mail.other.si").await;
    let neighbour = w.person("dan@another.si").await;
    w.key(
        &w.key,
        "POST",
        "/v1/suppressions",
        Some(json!({"kind":"domain","value":"OTHER.si","reason":"operator"})),
    )
    .await;
    for (profile, expected) in [
        (&bob, "suppressed"),
        (&org, "suppressed"),
        (&sub, "allowed"),
        (&neighbour, "allowed"),
    ] {
        assert_eq!(status(profile).await, expected, "{profile}");
    }
    // Contactability: normalized equality, domain entries, and no existence signal.
    let (code, check) = w
        .key(
            &w.key,
            "POST",
            "/v1/contactability",
            Some(json!({"identifiers":[
                {"kind":"email","value":"ANA@shop.com"},
                {"kind":"email","value":"stranger@other.si"},
                {"kind":"email","value":"dan@another.si"},
                {"kind":"email","value":"nobody@another.si"},
                {"kind":"domain","value":"other.si"}
            ]})),
        )
        .await;
    assert_eq!(code, StatusCode::OK, "{check}");
    let statuses: Vec<&str> = check["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        statuses,
        [
            "suppressed",
            "suppressed",
            "allowed",
            "allowed",
            "suppressed"
        ]
    );
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&check["results"][2]), keys(&check["results"][3]));
    let too_many: Vec<Value> = (0..33)
        .map(|i| json!({"kind":"email","value":format!("a{i}@shop.com")}))
        .collect();
    assert_eq!(
        w.key(
            &w.key,
            "POST",
            "/v1/contactability",
            Some(json!({ "identifiers": too_many }))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    // Only an integration administrator lists and lifts entries; lifting is idempotent.
    let (code, entries) = w.user("GET", "/v1/suppressions?limit=1", None).await;
    assert_eq!(code, StatusCode::OK, "{entries}");
    assert_eq!(entries["items"].as_array().unwrap().len(), 1);
    let (_, next) = w
        .user(
            "GET",
            &format!(
                "/v1/suppressions?limit=1&cursor={}",
                entries["next_cursor"].as_str().unwrap()
            ),
            None,
        )
        .await;
    let values: Vec<&str> = [&entries, &next]
        .iter()
        .map(|p| p["items"][0]["value"].as_str().unwrap())
        .collect();
    assert!(
        values.contains(&"ana@shop.com") && values.contains(&"other.si"),
        "{values:?}"
    );
    let path = format!("/v1/suppressions/{}", first["id"].as_str().unwrap());
    assert_eq!(
        w.user("DELETE", &path, None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        w.user("DELETE", &path, None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(status(&ana).await, "allowed");
    let actions: Vec<String> = sqlx::query_scalar("SELECT action FROM attribution_audit WHERE action LIKE 'suppression.%' ORDER BY created_at")
        .fetch_all(w.pool())
        .await
        .unwrap();
    assert_eq!(
        actions,
        [
            "suppression.create",
            "suppression.create",
            "suppression.delete"
        ]
    );
    w.c.f.close().await;
}

#[tokio::test]
async fn attribution_suppressions_competing_with_resolve_end_suppressed() {
    let w = Crm::new().await;
    for i in 0..4 {
        let email = format!("race{i}@shop.com");
        let suppress = w.key(
            &w.key,
            "POST",
            "/v1/suppressions",
            Some(json!({"kind":"email","value":email,"reason":"asked"})),
        );
        let resolve =
            w.resolve(json!({"identifiers":[{"kind":"email","value":email}],"kind":"person"}));
        let ((sc, sb), (rc, rb)) = tokio::join!(suppress, resolve);
        assert!(sc.is_success() && rc.is_success(), "{sb} {rb}");
        let (_, profile) = w.key(&w.key, "GET", &profile_path(&rb["id"]), None).await;
        assert_eq!(profile["contact_status"], "suppressed");
    }
    w.c.f.close().await;
}
