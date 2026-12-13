//! Profile erasure, idle retention and export over the production router, real
//! sessions, keys and PostgreSQL (plan 06, 06A).
use super::crm_tests::{Crm, join_all, profile_path};
use super::outreach_tests::{Out, Raw, id};
use super::pages_tests::Fixture as Pages;
use super::segments_tests::{conforms, schema};
use super::*;
use chrono::Utc;
use serde_json::{Value, json};

type Task<'a> = std::pin::Pin<Box<dyn std::future::Future<Output = (StatusCode, Value)> + 'a>>;

fn uuid(v: &Value) -> Uuid {
    Uuid::parse_str(v.as_str().unwrap_or_else(|| id(v))).unwrap()
}
fn code(r: &(StatusCode, Value)) -> (StatusCode, Option<&str>) {
    (r.0, r.1["code"].as_str())
}

async fn erase(w: &Crm, profile: Uuid, query: &str) -> (StatusCode, Value) {
    w.user("DELETE", &format!("/v1/profiles/{profile}{query}"), None)
        .await
}

async fn n(pool: &sqlx::PgPool, sql: &str, bind: Uuid) -> i64 {
    sqlx::query_scalar(sql)
        .bind(bind)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Enrollments whose entered stages differ from their history's stages (FTC-N002),
/// leaving out enrollments of profiles still being erased (G6, F3).
const BROKEN: &str = "SELECT count(*) FROM attribution_enrollments e WHERE e.company_id=$1 \
    AND NOT EXISTS(SELECT 1 FROM attribution_profiles p WHERE p.company_id=e.company_id AND p.id=e.profile_id AND p.erasing_at IS NOT NULL) \
    AND ARRAY(SELECT x.stage FROM attribution_enrollment_stages_entered x WHERE x.company_id=e.company_id AND x.enrollment_id=e.id ORDER BY 1) \
    IS DISTINCT FROM ARRAY(SELECT DISTINCT h.to_stage FROM attribution_enrollment_stage_changes h WHERE h.company_id=e.company_id AND h.enrollment_id=e.id AND h.to_stage IS NOT NULL ORDER BY 1)";

/// Rows anywhere that still name `profile`.
const REFERENCES: &str = "SELECT (SELECT count(*) FROM attribution_profiles WHERE id=$1 OR organization_id=$1) \
    +(SELECT count(*) FROM attribution_profile_identifiers WHERE profile_id=$1) \
    +(SELECT count(*) FROM attribution_profile_tags WHERE profile_id=$1) \
    +(SELECT count(*) FROM attribution_enrollments WHERE profile_id=$1) \
    +(SELECT count(*) FROM attribution_enrollment_stage_changes WHERE profile_id=$1) \
    +(SELECT count(*) FROM attribution_activities WHERE profile_id=$1) \
    +(SELECT count(*) FROM attribution_links WHERE profile_id=$1)";

/// Runs maintenance batches for the company until nothing is erasing, checking the
/// batch bound and the invariant for reachable profiles after each. Returns batches.
async fn maintain(w: &Crm, company: Uuid) -> usize {
    let pool = w.pool();
    let policy = w.c.f._database.config().retention;
    let mut batches = 0;
    loop {
        let erasing = n(
            pool,
            "SELECT count(*) FROM attribution_profiles WHERE company_id=$1 AND erasing_at IS NOT NULL",
            company,
        )
        .await;
        if erasing == 0 {
            return batches;
        }
        batches += 1;
        assert!(batches < 60, "erasure did not finish");
        let p = crate::adapters::retention::batch(pool, company, policy)
            .await
            .unwrap();
        assert!(p.rows <= 100, "{}", p.rows);
        assert_eq!(n(pool, BROKEN, company).await, 0, "batch {batches}");
    }
}

#[tokio::test]
async fn attribution_profile_erasure_route_access_flag_repeat_and_tokens() {
    let o = Out::new().await;
    o.enable().await;
    o.funnel().await;
    let w = &o.w;
    let ann = w.person("ann@example.com").await;
    let bob = w.person("bob@example.com").await;
    let ann_token = o.token_for(&ann, "email", "ann@example.com").await;
    let bob_token = o.token_for(&bob, "email", "bob@example.com").await;
    w.key(
        &w.key,
        "PUT",
        &format!("{}/tags/vip", profile_path(&ann["id"])),
        None,
    )
    .await;
    let a = uuid(&ann["id"]);
    let export = format!("{}/export", profile_path(&ann["id"]));
    // Keys never reach either route; a reader (no integrations:manage) neither.
    assert_eq!(
        w.key(&w.key, "DELETE", &profile_path(&ann["id"]), None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        w.key(&w.key, "GET", &export, None).await.0,
        StatusCode::FORBIDDEN
    );
    w.c.f.upstream.mode.store(3, Ordering::Release);
    assert_eq!(erase(w, a, "").await.0, StatusCode::FORBIDDEN);
    assert_eq!(w.user("GET", &export, None).await.0, StatusCode::FORBIDDEN);
    w.c.f.upstream.mode.store(0, Ordering::Release);
    for bad in [
        "?suppress_identifiers=yes",
        "?suppress_identifiers=",
        "?other=1",
    ] {
        assert_eq!(
            code(&erase(w, a, bad).await),
            (StatusCode::BAD_REQUEST, Some("query_invalid")),
            "{bad}"
        );
    }
    assert_eq!(erase(w, Uuid::new_v4(), "").await.0, StatusCode::NOT_FOUND);
    // Erasure with the flag: one entry by the same path as POST /v1/suppressions.
    let first = erase(w, a, "?suppress_identifiers=true").await;
    assert_eq!(first.0, StatusCode::ACCEPTED, "{}", first.1);
    conforms(&schema("ProfileErasure"), &first.1);
    assert_eq!(
        (
            &first.1["id"],
            &first.1["state"],
            &first.1["suppressions_added"]
        ),
        (&ann["id"], &json!("erasing"), &json!(1))
    );
    assert_eq!(first.1["store_id"], *w.store());
    let entry: (String, String, String) = sqlx::query_as(
        "SELECT reason,actor_kind,value FROM attribution_suppressions WHERE kind='email'",
    )
    .fetch_one(w.pool())
    .await
    .unwrap();
    assert_eq!(entry.0, "asked");
    assert_eq!(entry.1, "user");
    // A repeat changes nothing and reports no entries.
    let again = erase(w, a, "?suppress_identifiers=true").await;
    assert_eq!(again.0, StatusCode::ACCEPTED);
    assert_eq!(again.1["erasing_at"], first.1["erasing_at"]);
    assert_eq!(again.1["suppressions_added"], 0);
    let b = uuid(&bob["id"]);
    assert_eq!(erase(w, b, "").await.1["suppressions_added"], 0);
    // Released at once: identifiers and tags; a token only when not suppressed.
    for (sql, expected) in [
        (
            "SELECT count(*) FROM attribution_profile_identifiers WHERE profile_id=$1",
            0,
        ),
        (
            "SELECT count(*) FROM attribution_profile_tags WHERE profile_id=$1",
            0,
        ),
    ] {
        assert_eq!(n(w.pool(), sql, a).await, expected, "{sql}");
        assert_eq!(n(w.pool(), sql, b).await, expected, "{sql}");
    }
    let tokens: Vec<String> =
        sqlx::query_scalar("SELECT value FROM attribution_unsubscribe_tokens ORDER BY value")
            .fetch_all(w.pool())
            .await
            .unwrap();
    assert_eq!(tokens, vec!["ann@example.com".to_owned()]);
    let gone = o.page("GET", &bob_token, None).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    assert!(gone.body.contains("not valid"));
    assert_eq!(o.page("GET", &ann_token, None).await.status, StatusCode::OK);
    let audit: Vec<(String, String)> = sqlx::query_as(
        "SELECT action,actor_kind FROM attribution_audit WHERE action LIKE 'profile.erase%' OR action='suppression.create' ORDER BY created_at,action",
    )
    .fetch_all(w.pool())
    .await
    .unwrap();
    assert_eq!(
        audit,
        vec![
            ("suppression.create".into(), "user".into()),
            ("profile.erase.suppress".into(), "user".into()),
            ("profile.erase".into(), "user".into())
        ]
    );
    // Unreachable at once by every route that names it.
    let ap = profile_path(&ann["id"]);
    for (method, path, body) in [
        ("GET", ap.clone(), None),
        (
            "PATCH",
            ap.clone(),
            Some(json!({"revision":1,"display_name":"X"})),
        ),
        ("PUT", format!("{ap}/tags/again"), None),
        ("DELETE", format!("{ap}/tags/vip"), None),
        ("GET", format!("{ap}/activities"), None),
        (
            "POST",
            "/v1/enrollments".to_owned(),
            Some(json!({"campaign_id":w.c.campaign["id"],"profile_id":ann["id"]})),
        ),
    ] {
        let r = w.key(&w.key, method, &path, body).await;
        assert_eq!(r.0, StatusCode::NOT_FOUND, "{method} {path} {}", r.1);
    }
    assert_eq!(w.user("GET", &export, None).await.0, StatusCode::NOT_FOUND);
    let company = w.c.f.upstream.company.0;
    let (status, _) =
        super::pages_tests::page(w, &format!("/crm/profiles/{a}?company_id={company}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the profile page");
    assert_eq!(
        o.act(&ann, "after-erasure", "contacted").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        o.unsubscribe_link(
            &o.writer,
            json!({"profile_id":ann["id"],"identifier":{"kind":"email","value":"ann@example.com"}})
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (_, list) = w.key(&w.key, "GET", "/v1/profiles", None).await;
    assert!(
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["id"] != ann["id"] && p["id"] != bob["id"]),
        "{list}"
    );
    // The same contact resolves to a new profile; it starts suppressed.
    let again = w.person("ann@example.com").await;
    assert_ne!(again["id"], ann["id"]);
    assert_eq!(again["contact_status"], "suppressed");
    // An enrollment of an erasing profile cannot be changed.
    let carol = w.person("carol@example.com").await;
    let (_, enrollment) = w
        .key(
            &w.key,
            "POST",
            "/v1/enrollments",
            Some(json!({"campaign_id":w.c.campaign["id"],"profile_id":carol["id"]})),
        )
        .await;
    erase(w, uuid(&carol["id"]), "").await;
    let patch = w
        .key(
            &w.key,
            "PATCH",
            &format!("/v1/enrollments/{}", id(&enrollment)),
            Some(json!({"revision":1,"stage":"contacted"})),
        )
        .await;
    assert_eq!(patch.0, StatusCode::NOT_FOUND, "{}", patch.1);
    // An erasing organization is refused like an absent one, and gets no links; a
    // click on its earlier link stays an anonymous click.
    let org = w.org("acme-corp.com").await;
    let (_, link) = o
        .prospect(&org, &w.c.ad, "https://shop.merchant.com/offer")
        .await;
    o.age(&link, 600).await;
    erase(w, uuid(&org["id"]), "").await;
    let member = w
        .resolve(json!({"identifiers":[{"kind":"email","value":"dan@acme-corp.com"}],"kind":"person","organization_id":org["id"]}))
        .await;
    assert_eq!(
        code(&member),
        (StatusCode::BAD_REQUEST, Some("organization_invalid"))
    );
    assert_eq!(
        o.prospect(&org, &w.c.ad, "https://shop.merchant.com/offer")
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let clicked = o.clicked().await.len();
    let r = o.click(link["code"].as_str().unwrap(), &[]).await;
    assert_eq!(r.status, StatusCode::FOUND);
    assert_eq!(
        o.clicked().await.len(),
        clicked,
        "no activity for an erasing profile"
    );
    assert_eq!(
        o.count("SELECT count(*) FROM attribution_clicks").await,
        1,
        "the click itself is kept"
    );
    o.close().await;
}

#[tokio::test]
async fn attribution_profile_retention_erasure_completes_across_batches() {
    let f = Pages::on(Crm::new().await).await;
    let w = &f.w;
    let company = f.company;
    // An organization with more members than one batch, and a prospect link.
    let org = f.seed.profile("organization", json!({})).await;
    sqlx::query("INSERT INTO attribution_profiles(id,company_id,store_id,kind,display_name,organization_id) SELECT gen_random_uuid(),$1,$2,'person','Member',$3 FROM generate_series(1,150)")
        .bind(company).bind(f.store).bind(org).execute(w.pool()).await.unwrap();
    let link = Uuid::new_v4();
    sqlx::query("INSERT INTO attribution_links(id,company_id,store_id,ad_id,code,destination,placement,profile_id) VALUES($1,$2,$3,$4,repeat('p',24),'https://shop.example.test/','email',$5)")
        .bind(link).bind(company).bind(f.store).bind(f.ad).bind(org).execute(w.pool()).await.unwrap();
    // P0 has an email, a tag, an enrollment with history and entered rows, an activity.
    let p0 = f.p[0];
    assert_eq!(
        erase(w, p0, "?suppress_identifiers=true").await.0,
        StatusCode::ACCEPTED
    );
    assert_eq!(erase(w, org, "").await.0, StatusCode::ACCEPTED);
    let batches = maintain(w, company).await;
    assert!(batches >= 2, "erasure resumes across batches: {batches}");
    for erased in [p0, org] {
        assert_eq!(n(w.pool(), REFERENCES, erased).await, 0, "{erased}");
    }
    // Entries, links and members stay; members lose the organization, once.
    assert_eq!(
        n(
            w.pool(),
            "SELECT count(*) FROM attribution_suppressions WHERE company_id=$1",
            company
        )
        .await,
        1
    );
    assert_eq!(
        n(w.pool(), "SELECT count(*) FROM attribution_links WHERE id=$1 AND profile_id IS NULL AND revision=2", link).await,
        1
    );
    assert_eq!(
        n(w.pool(), "SELECT count(*) FROM attribution_profiles WHERE company_id=$1 AND display_name='Member' AND organization_id IS NULL AND revision=2", company).await,
        150
    );
    // Other profiles' rows are untouched.
    assert_eq!(
        n(
            w.pool(),
            "SELECT count(*) FROM attribution_enrollments WHERE company_id=$1",
            company
        )
        .await,
        3
    );
    assert_eq!(n(w.pool(), BROKEN, company).await, 0);
    f.w.c.f.close().await;
}

#[tokio::test]
async fn attribution_profile_retention_interrupted_batch_rolls_back_and_poison_tenant_isolated() {
    let f = Pages::on(Crm::new().await).await;
    let w = &f.w;
    let policy = w.c.f._database.config().retention;
    // A second tenant with its own erasing profile.
    let other = f.seed.foreign().await;
    let theirs = other.profile("person", json!({})).await;
    other.tag(theirs, "x").await;
    sqlx::query("UPDATE attribution_profiles SET erasing_at=clock_timestamp() WHERE id=$1")
        .bind(theirs)
        .execute(w.pool())
        .await
        .unwrap();
    // A DELETE that misses its deadline changes nothing, and a retry applies it.
    let mut blocker = w.pool().begin().await.unwrap();
    sqlx::query("SELECT 1 FROM attribution_profiles WHERE id=$1 FOR UPDATE")
        .bind(f.p[0])
        .execute(&mut *blocker)
        .await
        .unwrap();
    let late = erase(w, f.p[0], "").await;
    // The pool's lock_timeout (2 s) ends the wait: 503, nothing applied.
    assert_eq!(late.0, StatusCode::SERVICE_UNAVAILABLE, "{}", late.1);
    blocker.rollback().await.unwrap();
    assert_eq!(
        n(
            w.pool(),
            "SELECT count(*) FROM attribution_profiles WHERE id=$1 AND erasing_at IS NULL",
            f.p[0]
        )
        .await,
        1
    );
    assert_eq!(
        n(
            w.pool(),
            "SELECT count(*) FROM attribution_audit WHERE resource_id=$1",
            f.p[0]
        )
        .await,
        0
    );
    assert_eq!(erase(w, f.p[0], "").await.0, StatusCode::ACCEPTED);
    // A batch held at its last step past the deadline rolls back as a whole; the
    // other tenant's batch, running at the same time, completes.
    let before = n(
        w.pool(),
        "SELECT count(*) FROM attribution_enrollments WHERE profile_id=$1",
        f.p[0],
    )
    .await;
    let mut blocker = w.pool().begin().await.unwrap();
    sqlx::query("SELECT 1 FROM attribution_profiles WHERE id=$1 FOR UPDATE")
        .bind(f.p[0])
        .execute(&mut *blocker)
        .await
        .unwrap();
    let (poisoned, healthy) = tokio::join!(
        crate::adapters::retention::batch(w.pool(), f.company, policy),
        crate::adapters::retention::batch(w.pool(), other.company, policy)
    );
    assert!(poisoned.is_err());
    assert!(healthy.is_ok());
    assert_eq!(n(w.pool(), REFERENCES, theirs).await, 0);
    assert_eq!(
        n(
            w.pool(),
            "SELECT count(*) FROM attribution_enrollments WHERE profile_id=$1",
            f.p[0]
        )
        .await,
        before,
        "rolled back"
    );
    blocker.rollback().await.unwrap();
    maintain(w, f.company).await;
    assert_eq!(n(w.pool(), REFERENCES, f.p[0]).await, 0);
    f.w.c.f.close().await;
}

/// Sets the profile's last sign of life far back and returns it.
async fn age(pool: &sqlx::PgPool, profile: Uuid) -> chrono::DateTime<Utc> {
    sqlx::query_scalar("UPDATE attribution_profiles SET active_at=clock_timestamp()-interval '500 days' WHERE id=$1 RETURNING active_at")
        .bind(profile)
        .fetch_one(pool)
        .await
        .unwrap()
}
async fn active(pool: &sqlx::PgPool, profile: Uuid) -> chrono::DateTime<Utc> {
    sqlx::query_scalar("SELECT active_at FROM attribution_profiles WHERE id=$1")
        .bind(profile)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn attribution_profile_retention_each_writer_sets_last_sign_of_life() {
    let o = Out::new().await;
    o.enable().await;
    o.funnel().await;
    let w = &o.w;
    let org = w.org("acme-corp.com").await;
    let person = w.person("eve@acme-corp.com").await;
    let (pid, oid) = (uuid(&person["id"]), uuid(&org["id"]));
    let pp = profile_path(&person["id"]);
    let moved = async |what: &str, profile: Uuid, old: chrono::DateTime<Utc>| {
        assert!(active(w.pool(), profile).await > old, "{what} counts");
    };
    let mut old = age(w.pool(), pid).await;
    w.person("eve@acme-corp.com").await;
    moved("a resolve that only matches", pid, old).await;
    old = age(w.pool(), pid).await;
    let r = w
        .key(
            &w.key,
            "PATCH",
            &pp,
            Some(json!({"revision":1,"display_name":"Eve"})),
        )
        .await;
    assert!(r.0.is_success(), "{}", r.1);
    moved("a patch", pid, old).await;
    for method in ["PUT", "DELETE"] {
        old = age(w.pool(), pid).await;
        w.key(&w.key, method, &format!("{pp}/tags/lead"), None)
            .await;
        moved(method, pid, old).await;
    }
    // An activity counts at its own time, and never moves the mark back.
    age(w.pool(), pid).await;
    let at = Utc::now() - chrono::Duration::days(1);
    let r = w
        .key(&o.writer, "POST", "/v1/activities", Some(json!({"activity_key":"old-1","profile_id":person["id"],"type":"step.contacted","occurred_at":at.to_rfc3339()})))
        .await;
    assert!(r.0.is_success(), "{}", r.1);
    assert_eq!(active(w.pool(), pid).await.timestamp(), at.timestamp());
    let r = w
        .key(&o.writer, "POST", "/v1/activities", Some(json!({"activity_key":"old-2","profile_id":person["id"],"type":"step.contacted","occurred_at":(at - chrono::Duration::days(2)).to_rfc3339()})))
        .await;
    assert!(r.0.is_success(), "{}", r.1);
    assert_eq!(active(w.pool(), pid).await.timestamp(), at.timestamp());
    old = age(w.pool(), pid).await;
    let (_, enrollment) = w
        .key(
            &w.key,
            "POST",
            "/v1/enrollments",
            Some(json!({"campaign_id":w.c.campaign["id"],"profile_id":person["id"]})),
        )
        .await;
    moved("an enrollment", pid, old).await;
    old = age(w.pool(), pid).await;
    let r = w
        .key(
            &w.key,
            "PATCH",
            &format!("/v1/enrollments/{}", id(&enrollment)),
            Some(json!({"revision":1,"stage":"replied"})),
        )
        .await;
    assert!(r.0.is_success(), "{}", r.1);
    moved("an enrollment change", pid, old).await;
    old = age(w.pool(), pid).await;
    o.token_for(&person, "email", "eve@acme-corp.com").await;
    moved("an unsubscribe link", pid, old).await;
    // An enrollment made by a back-dated activity counts at the activity's time
    // (FTC-P06-B1-S1).
    age(w.pool(), oid).await;
    let back = Utc::now() - chrono::Duration::days(3);
    let r = w
        .key(&o.writer, "POST", "/v1/activities", Some(json!({"activity_key":"org-1","profile_id":org["id"],"type":"step.contacted","occurred_at":back.to_rfc3339(),"campaign_id":w.c.campaign["id"]})))
        .await;
    assert!(r.0.is_success(), "{}", r.1);
    assert_eq!(
        n(
            w.pool(),
            "SELECT count(*) FROM attribution_enrollments WHERE profile_id=$1",
            oid
        )
        .await,
        1
    );
    assert_eq!(active(w.pool(), oid).await.timestamp(), back.timestamp());
    old = age(w.pool(), oid).await;
    let r = o
        .prospect(&org, &w.c.ad, "https://shop.merchant.com/offer")
        .await;
    assert!(r.0.is_success(), "{}", r.1);
    moved("a prospect link", oid, old).await;
    // Not signs of life: reads, export, a do-not-contact entry.
    let old = age(w.pool(), pid).await;
    w.key(&w.key, "GET", &pp, None).await;
    w.key(&w.key, "GET", &format!("{pp}/activities"), None)
        .await;
    assert_eq!(
        w.user("GET", &format!("{pp}/export"), None).await.0,
        StatusCode::OK
    );
    w.key(
        &w.key,
        "POST",
        "/v1/suppressions",
        Some(json!({"kind":"email","value":"eve@acme-corp.com","reason":"operator"})),
    )
    .await;
    assert_eq!(active(w.pool(), pid).await, old);
    o.close().await;
}

#[tokio::test]
async fn attribution_profile_retention_erasure_races_every_writer_and_maintenance() {
    let o = Out::new().await;
    o.enable().await;
    o.funnel().await;
    let w = &o.w;
    let company = w.c.f.upstream.company.0;
    let seed = super::segments_tests::Seed::of(w);
    let second = seed.campaign(&["a"], &[]).await;
    for round in 0..4 {
        let domain = format!("race{round}-corp.com");
        let org = w.org(&domain).await;
        let target = uuid(&org["id"]);
        let (_, enrollment) = w
            .key(
                &w.key,
                "POST",
                "/v1/enrollments",
                Some(json!({"campaign_id":w.c.campaign["id"],"profile_id":org["id"]})),
            )
            .await;
        // The racing DELETE goes first, second or later depending on the round.
        let key = format!("race-{round}");
        let patch = format!("/v1/enrollments/{}", id(&enrollment));
        let delete: Task = Box::pin(erase(w, target, ""));
        let mut tasks: Vec<Task> = vec![
            Box::pin(w.resolve(json!({"identifiers":[{"kind":"domain","value":domain}],"kind":"organization"}))),
            Box::pin(o.act(&org, &key, "contacted")),
            Box::pin(w.key(&w.key, "POST", "/v1/enrollments", Some(json!({"campaign_id":second,"profile_id":org["id"]})))),
            Box::pin(w.key(&w.key, "PATCH", &patch, Some(json!({"revision":1,"stage":"replied"})))),
            Box::pin(w.resolve(json!({"identifiers":[{"kind":"email","value":format!("m{round}@{domain}")}],"kind":"person","organization_id":org["id"]}))),
            Box::pin(async {
                let policy = w.c.f._database.config().retention;
                match crate::adapters::retention::batch(w.pool(), company, policy).await {
                    Ok(p) => (StatusCode::OK, json!({"rows": p.rows})),
                    Err(_) => (StatusCode::SERVICE_UNAVAILABLE, Value::Null),
                }
            }),
        ];
        tasks.insert(round.min(tasks.len()), delete);
        let results = join_all(tasks).await;
        let deleted = &results[round];
        assert_eq!(deleted.0, StatusCode::ACCEPTED, "{}", deleted.1);
        let erasing_at: chrono::DateTime<Utc> =
            serde_json::from_value(deleted.1["erasing_at"].clone()).unwrap();
        for (i, r) in results.iter().enumerate() {
            let allowed = r.0.is_success()
                || r.0 == StatusCode::NOT_FOUND
                || code(r) == (StatusCode::BAD_REQUEST, Some("organization_invalid"))
                // The racing activity may move the enrollment before the patch.
                || code(r) == (StatusCode::CONFLICT, Some("stale_revision"));
            assert!(allowed, "round {round} task {i}: {} {}", r.0, r.1);
        }
        // Nothing was attached to the profile once it was erasing.
        let late: i64 = sqlx::query_scalar("SELECT (SELECT count(*) FROM attribution_activities WHERE profile_id=$1 AND received_at>$2)+(SELECT count(*) FROM attribution_enrollments WHERE profile_id=$1 AND entered_at>$2)+(SELECT count(*) FROM attribution_profiles WHERE organization_id=$1 AND created_at>$2)+(SELECT count(*) FROM attribution_profile_identifiers WHERE profile_id=$1)+(SELECT count(*) FROM attribution_enrollment_stage_changes WHERE profile_id=$1 AND changed_at>$2)")
            .bind(target).bind(erasing_at).fetch_one(w.pool()).await.unwrap();
        assert_eq!(late, 0, "round {round}");
        maintain(w, company).await;
        assert_eq!(n(w.pool(), REFERENCES, target).await, 0, "round {round}");
        let after = w.org(&domain).await;
        assert_ne!(after["id"], org["id"]);
    }
    assert_eq!(n(w.pool(), BROKEN, company).await, 0);
    o.close().await;
}

#[tokio::test]
async fn attribution_profile_retention_competing_claimants_take_a_tenant_once() {
    let f = Pages::on(Crm::new().await).await;
    let w = &f.w;
    erase(w, f.p[0], "").await;
    for _ in 0..5 {
        sqlx::query("UPDATE attribution_tenants SET maintenance_due_at=clock_timestamp()-interval '1 second' WHERE company_id=$1")
            .bind(f.company).execute(w.pool()).await.unwrap();
        let (a, b) = tokio::join!(
            crate::adapters::retention::claim(w.pool()),
            crate::adapters::retention::claim(w.pool())
        );
        let (a, b) = (a.unwrap(), b.unwrap());
        let taken = a.iter().chain(&b).filter(|c| **c == f.company).count();
        assert_eq!(taken, 1, "{a:?} {b:?}");
    }
    maintain(w, f.company).await;
    assert_eq!(n(w.pool(), REFERENCES, f.p[0]).await, 0);
    f.w.c.f.close().await;
}

/// The export read whole, up to twice its byte bound.
async fn export_raw(w: &Crm, profile: Uuid) -> Raw {
    let f = &w.c.f;
    let request = f
        .request(&format!("/v1/profiles/{profile}/export"))
        .method("GET")
        .header("x-company-id", f.upstream.company.0.to_string())
        .body(Body::empty())
        .unwrap();
    let r = f.app.clone().oneshot(request).await.unwrap();
    let status = r.status();
    let headers = r.headers().clone();
    let bytes = axum::body::to_bytes(r.into_body(), 16 * 1024 * 1024)
        .await
        .unwrap();
    Raw {
        status,
        headers,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

/// Inserts `count` activities with `bytes` of property text each.
async fn bulk_activities(f: &Pages, profile: Uuid, count: i64, bytes: i64) {
    sqlx::query("INSERT INTO attribution_activities(id,company_id,store_id,profile_id,type_id,type_name,type_revision,channel,direction,occurred_at,properties,actor_kind,actor_id,activity_key,fingerprint,suppressed_at_write) \
        SELECT gen_random_uuid(),t.company_id,t.store_id,$2,t.id,t.name,1,t.channel,t.direction,clock_timestamp()-g*interval '1 second',jsonb_build_object('note',repeat('x',$4::int)),'merchant',$2,'bulk:'||$2||':'||g,decode(repeat('00',32),'hex'),false \
        FROM attribution_activity_types t CROSS JOIN generate_series(1,$3) g WHERE t.company_id=$1 AND t.name='email.sent'")
        .bind(f.company).bind(profile).bind(count).bind(bytes)
        .execute(f.w.pool()).await.unwrap();
}

#[tokio::test]
async fn attribution_profile_export_content_headers_bound_and_access() {
    let f = Pages::on(Crm::new().await).await;
    let w = &f.w;
    f.seed.suppress("email", "ann@example.com").await;
    sqlx::query("INSERT INTO attribution_links(id,company_id,store_id,ad_id,code,destination,placement,profile_id) VALUES(gen_random_uuid(),$1,$2,$3,repeat('q',24),'https://shop.example.test/','email',$4)")
        .bind(f.company).bind(f.store).bind(f.ad).bind(f.p[0]).execute(w.pool()).await.unwrap();
    let r = export_raw(w, f.p[0]).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(r.headers["content-type"], "application/json");
    assert_eq!(r.headers["cache-control"], "no-store");
    assert_eq!(
        r.headers["content-disposition"],
        format!("attachment; filename=profile-{}.json", f.p[0]).as_str()
    );
    let doc: Value = serde_json::from_str(&r.body).unwrap();
    assert_eq!(doc["format"], "attribution.profile-export.v1");
    // Every object in the document has exactly the contract's properties.
    let contract = schema("ProfileExport");
    conforms(&contract, &doc);
    conforms(&schema("Profile"), &doc["profile"]);
    let items = |field: &str| contract["properties"][field]["items"].clone();
    for field in [
        "suppressions",
        "enrollments",
        "activities",
        "prospect_links",
    ] {
        let rows = doc[field].as_array().unwrap();
        assert!(!rows.is_empty(), "the fixture fills {field}");
        rows.iter().for_each(|row| conforms(&items(field), row));
    }
    let history = items("enrollments")["properties"]["history"]["items"].clone();
    for row in doc["enrollments"][0]["history"].as_array().unwrap() {
        conforms(&history, row);
    }
    assert_eq!(doc["profile"]["id"], json!(f.p[0]));
    assert_eq!(doc["profile"]["identifiers"][0]["value"], "ann@example.com");
    assert_eq!(doc["profile"]["tags"], json!(["flow"]));
    assert_eq!(doc["suppressions"][0]["value"], "ann@example.com");
    let enrollments = doc["enrollments"].as_array().unwrap();
    assert_eq!(enrollments.len(), 1);
    assert_eq!(enrollments[0]["stage"], "won");
    assert_eq!(enrollments[0]["campaign_name"], "Campaign");
    let stages: Vec<&Value> = enrollments[0]["history"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| &h["to_stage"])
        .collect();
    assert_eq!(stages, vec![&Value::Null, &json!("new"), &json!("won")]);
    assert_eq!(
        doc["activities"][0]["properties"]["subject"],
        "<i>Hello</i>"
    );
    assert_eq!(doc["prospect_links"].as_array().unwrap().len(), 1);
    for secret in [
        "token",
        "\"code\"",
        "fingerprint",
        "activity_key",
        "actor_id",
    ] {
        assert!(!r.body.contains(secret), "export carries {secret}");
    }
    assert_eq!(
        n(w.pool(), "SELECT count(*) FROM attribution_audit WHERE action='profile.export' AND resource_id=$1", f.p[0]).await,
        1
    );
    // Bounds: rows of activities, and bytes with fewer rows than that.
    bulk_activities(&f, f.p[1], 10_001, 1).await;
    let rows = export_raw(w, f.p[1]).await;
    assert_eq!(rows.status, StatusCode::BAD_REQUEST);
    assert!(rows.body.contains("export_too_large"), "{}", rows.body);
    bulk_activities(&f, f.p[2], 9_000, 500).await;
    let bytes = export_raw(w, f.p[2]).await;
    assert_eq!(bytes.status, StatusCode::BAD_REQUEST);
    assert!(bytes.body.contains("export_too_large"), "{}", bytes.body);
    // The largest export inside the bound, measured.
    bulk_activities(&f, f.p[3], 7_500, 500).await;
    let started = std::time::Instant::now();
    let largest = export_raw(w, f.p[3]).await;
    let elapsed = started.elapsed();
    assert_eq!(largest.status, StatusCode::OK);
    println!(
        "export worst case: 7500 activities x 500 property bytes -> {} bytes in {elapsed:?}",
        largest.body.len()
    );
    // A read held past the two-second deadline is refused whole (FTC-P06-B1-F1).
    let mut blocker = w.pool().begin().await.unwrap();
    sqlx::query("LOCK TABLE attribution_activities IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let started = std::time::Instant::now();
    let late = export_raw(w, f.p[0]).await;
    let waited = started.elapsed();
    blocker.rollback().await.unwrap();
    assert_eq!(
        late.status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{}",
        late.body
    );
    assert!(late.body.contains("query_timeout"), "{}", late.body);
    assert!(
        waited < std::time::Duration::from_millis(3500),
        "{waited:?}"
    );
    // Absent or erasing is 404.
    erase(w, f.p[0], "").await;
    assert_eq!(export_raw(w, f.p[0]).await.status, StatusCode::NOT_FOUND);
    assert_eq!(
        export_raw(w, Uuid::new_v4()).await.status,
        StatusCode::NOT_FOUND
    );
    f.w.c.f.close().await;
}

/// Tables holding customer records; each has a row of the fixture company.
const CRM_TABLES: [&str; 12] = [
    "attribution_profiles",
    "attribution_profile_identifiers",
    "attribution_profile_tags",
    "attribution_suppressions",
    "attribution_unsubscribe_tokens",
    "attribution_segments",
    "attribution_activity_types",
    "attribution_activities",
    "attribution_enrollments",
    "attribution_enrollment_stage_changes",
    "attribution_enrollment_stages_entered",
    "attribution_links",
];

#[tokio::test]
async fn attribution_profile_lifecycle_every_crm_route_refused_then_purged() {
    let o = Out::new().await;
    o.enable().await;
    o.funnel().await;
    let w = &o.w;
    let company = w.c.f.upstream.company.0;
    let all = Crm::issue(
        &w.c,
        w.store(),
        &[
            "profiles:read",
            "profiles:write",
            "activities:write",
            "definitions:write",
            "links:write",
            "links:read",
            "analytics:read",
        ],
    )
    .await;
    // One row in every customer-record table.
    let person = w.person("lee@example.com").await;
    w.key(
        &w.key,
        "PUT",
        &format!("{}/tags/vip", profile_path(&person["id"])),
        None,
    )
    .await;
    let token = o.token_for(&person, "email", "lee@example.com").await;
    let org = w.org("lee-corp.com").await;
    o.prospect(&org, &w.c.ad, "https://shop.merchant.com/offer")
        .await;
    let (_, enrollment) = w
        .key(
            &w.key,
            "POST",
            "/v1/enrollments",
            Some(json!({"campaign_id":w.c.campaign["id"],"profile_id":person["id"]})),
        )
        .await;
    assert_eq!(
        o.act(&person, "lifecycle", "contacted").await.0,
        StatusCode::CREATED
    );
    let (_, segment) = w
        .key(
            &o.defs,
            "POST",
            "/v1/segments",
            Some(json!({"name":"Lifecycle","rule":{"tag":"vip"}})),
        )
        .await;
    let (_, entry) = w
        .key(
            &w.key,
            "POST",
            "/v1/suppressions",
            Some(json!({"kind":"email","value":"gone@example.com","reason":"operator"})),
        )
        .await;
    let type_id: Uuid =
        sqlx::query_scalar("SELECT id FROM attribution_activity_types WHERE name='step.contacted'")
            .fetch_one(w.pool())
            .await
            .unwrap();
    for table in CRM_TABLES {
        assert!(w.count(table).await > 0, "fixture fills {table}");
    }
    let (p, c, e, s, st) = (
        id(&person),
        id(&w.c.campaign),
        id(&enrollment),
        id(&segment),
        w.store().as_str().unwrap(),
    );
    let period = "start=2026-03-20T00:00:00Z&end=2026-04-05T00:00:00Z&timezone=UTC";
    let routes: Vec<(&str, String, Option<Value>)> = vec![
        ("GET", "/v1/profiles".into(), None),
        (
            "POST",
            "/v1/profiles/resolve".into(),
            Some(
                json!({"identifiers":[{"kind":"email","value":"new@example.com"}],"kind":"person"}),
            ),
        ),
        ("GET", format!("/v1/profiles/{p}"), None),
        (
            "PATCH",
            format!("/v1/profiles/{p}"),
            Some(json!({"revision":1,"display_name":"X"})),
        ),
        ("DELETE", format!("/v1/profiles/{p}"), None),
        ("GET", format!("/v1/profiles/{p}/export"), None),
        ("PUT", format!("/v1/profiles/{p}/tags/new"), None),
        ("DELETE", format!("/v1/profiles/{p}/tags/vip"), None),
        ("GET", "/v1/tags".into(), None),
        ("GET", "/v1/suppressions".into(), None),
        (
            "POST",
            "/v1/suppressions".into(),
            Some(json!({"kind":"email","value":"x@example.com","reason":"operator"})),
        ),
        ("DELETE", format!("/v1/suppressions/{}", id(&entry)), None),
        (
            "POST",
            "/v1/contactability".into(),
            Some(json!({"identifiers":[{"kind":"email","value":"lee@example.com"}]})),
        ),
        ("GET", "/v1/activity-types".into(), None),
        (
            "POST",
            "/v1/activity-types".into(),
            Some(json!({"name":"call.made","channel":"phone","direction":"outbound"})),
        ),
        ("GET", format!("/v1/activity-types/{type_id}"), None),
        (
            "PATCH",
            format!("/v1/activity-types/{type_id}"),
            Some(json!({"revision":1,"enabled":false})),
        ),
        ("GET", "/v1/activities".into(), None),
        (
            "POST",
            "/v1/activities".into(),
            Some(
                json!({"activity_key":"k2","profile_id":p,"type":"step.contacted","occurred_at":Utc::now().to_rfc3339()}),
            ),
        ),
        ("GET", format!("/v1/profiles/{p}/activities"), None),
        ("GET", format!("/v1/campaigns/{c}/stages"), None),
        (
            "PUT",
            format!("/v1/campaigns/{c}/stages"),
            Some(json!({"revision":2,"stages":["a"],"final_stages":[]})),
        ),
        ("GET", "/v1/enrollments".into(), None),
        (
            "POST",
            "/v1/enrollments".into(),
            Some(json!({"campaign_id":c,"profile_id":id(&org)})),
        ),
        ("GET", format!("/v1/enrollments/{e}"), None),
        (
            "PATCH",
            format!("/v1/enrollments/{e}"),
            Some(json!({"revision":2,"stage":"won"})),
        ),
        ("GET", format!("/v1/enrollments/{e}/history"), None),
        (
            "POST",
            "/v1/unsubscribe-links".into(),
            Some(json!({"profile_id":p,"identifier":{"kind":"email","value":"lee@example.com"}})),
        ),
        ("GET", format!("/v1/stores/{st}/prospect-links"), None),
        (
            "PUT",
            format!("/v1/stores/{st}/prospect-links"),
            Some(json!({"enabled":false,"acknowledge_legal_basis":false})),
        ),
        (
            "POST",
            "/v1/prospect-links".into(),
            Some(
                json!({"profile_id":id(&org),"ad_id":w.c.ad["id"],"destination":"https://shop.merchant.com/offer","placement":"email"}),
            ),
        ),
        ("GET", "/v1/segments".into(), None),
        (
            "POST",
            "/v1/segments".into(),
            Some(json!({"name":"Other","rule":{"tag":"x"}})),
        ),
        ("GET", format!("/v1/segments/{s}"), None),
        (
            "PATCH",
            format!("/v1/segments/{s}"),
            Some(json!({"revision":1,"name":"Renamed"})),
        ),
        ("GET", format!("/v1/segments/{s}/profiles"), None),
        ("GET", format!("/v1/segments/{s}/count"), None),
        ("GET", format!("/v1/activity-analytics?{period}"), None),
        (
            "GET",
            format!("/v1/activity-analytics/export?{period}"),
            None,
        ),
        ("GET", format!("/v1/campaigns/{c}/flow?{period}"), None),
    ];
    let pages = [
        "/crm/profiles".to_owned(),
        format!("/crm/profiles/{p}"),
        "/crm/activity-types".into(),
        "/crm/segments".into(),
        format!("/crm/segments/{s}"),
        format!("/crm/campaigns/{c}"),
        format!("/crm/campaigns/{c}/flow"),
        format!("/crm/campaigns/{c}/flow/members?stage=contacted&mode=now"),
    ];
    let counts = async || {
        let mut out = Vec::new();
        for table in CRM_TABLES.iter().chain(&["attribution_audit"]) {
            out.push(w.count(table).await);
        }
        out
    };
    let before = counts().await;
    for (state, version) in [("suspended", 2), ("deleted", 3)] {
        // A deleted company has no name and its purge requested (table CHECK).
        sqlx::query("UPDATE attribution_tenants SET state=$2,version=$3,display_name=CASE WHEN $2='deleted' THEN NULL ELSE display_name END,purge_requested=purge_requested OR $2='deleted' WHERE company_id=$1")
            .bind(company).bind(state).bind(version).execute(w.pool()).await.unwrap();
        for (method, path, body) in &routes {
            let by_user = w.user(method, path, body.clone()).await;
            assert_eq!(
                by_user.0,
                StatusCode::FORBIDDEN,
                "{state} user {method} {path} {}",
                by_user.1
            );
            let by_key = w.key(&all, method, path, body.clone()).await;
            assert_eq!(
                by_key.0,
                StatusCode::FORBIDDEN,
                "{state} key {method} {path} {}",
                by_key.1
            );
        }
        for path in &pages {
            let sep = if path.contains('?') { '&' } else { '?' };
            let r = w
                .user("GET", &format!("{path}{sep}company_id={company}"), None)
                .await;
            assert_eq!(r.0, StatusCode::FORBIDDEN, "{state} page {path}");
        }
        // The recipient page records nothing and says only that (FTC-N003 r2).
        let page = o.page("POST", &token, Some("confirm=1")).await;
        assert_eq!(page.status, StatusCode::SERVICE_UNAVAILABLE, "{state}");
        assert!(page.body.contains("Not recorded"));
        assert_eq!(counts().await, before, "{state}: nothing written");
    }
    // A deleted company's customer records are purged in bounded batches.
    let policy = w.c.f._database.config().retention;
    for _ in 0..40 {
        if crate::adapters::retention::batch(w.pool(), company, policy)
            .await
            .unwrap()
            .purged
        {
            break;
        }
    }
    for table in CRM_TABLES {
        assert_eq!(
            n(
                w.pool(),
                &format!("SELECT count(*) FROM {table} WHERE company_id=$1"),
                company
            )
            .await,
            0,
            "{table}"
        );
    }
    o.close().await;
}

#[test]
fn attribution_profiles_logging_carries_no_identifier_attribute_or_property() {
    super::super::boundary_tests::in_log_fixture_process(
        module_path!(),
        "attribution_profiles_logging_carries_no_identifier_attribute_or_property",
        logging_run,
    );
}
/// A representative run through customer-record paths, successes and refusals,
/// with distinctive values; the captured log must contain none of them (06B.4).
async fn logging_run() {
    let output = super::super::boundary_tests::LogOutput::default();
    let writer = output.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::DEBUG)
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::NEW)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let o = Out::new().await;
    o.enable().await;
    o.funnel().await;
    let w = &o.w;
    const EMAIL: &str = "privatemarker@markerco.example.com";
    const DOMAIN: &str = "markercorp-private.com";
    const NAME: &str = "Private Name Marker";
    const ATTRIBUTE: &str = "private-attribute-marker";
    const PROPERTY: &str = "private-property-marker";
    const TAG: &str = "privatetagmarker";
    let (_, person) = w
        .resolve(json!({"identifiers":[{"kind":"email","value":EMAIL},{"kind":"phone","value":"+38640111222"}],"kind":"person","display_name":NAME,"attributes":{"note":ATTRIBUTE}}))
        .await;
    let org = w.org(DOMAIN).await;
    let pp = profile_path(&person["id"]);
    w.key(&w.key, "PUT", &format!("{pp}/tags/{TAG}"), None)
        .await;
    // A refusal that echoes nothing: two owners for one request.
    let conflict = w
        .resolve(json!({"identifiers":[{"kind":"email","value":EMAIL},{"kind":"domain","value":DOMAIN}],"kind":"person"}))
        .await;
    assert_eq!(conflict.0, StatusCode::CONFLICT);
    // Properties: the declared type takes a `note` text property.
    let r = w
        .key(&o.defs, "POST", "/v1/activity-types", Some(json!({"name":"note.added","channel":"other","direction":"internal","properties":[{"name":"text","type":"string"}]})))
        .await;
    assert!(r.0.is_success(), "{}", r.1);
    let r = w
        .key(&o.writer, "POST", "/v1/activities", Some(json!({"activity_key":"log-1","profile_id":person["id"],"type":"note.added","occurred_at":Utc::now().to_rfc3339(),"properties":{"text":PROPERTY}})))
        .await;
    assert!(r.0.is_success(), "{}", r.1);
    let r = w
        .key(&o.writer, "POST", "/v1/activities", Some(json!({"activity_key":"log-1","profile_id":person["id"],"type":"note.added","occurred_at":Utc::now().to_rfc3339(),"properties":{"text":format!("{PROPERTY}-other")}})))
        .await;
    assert_eq!(r.0, StatusCode::CONFLICT);
    o.act(&person, "log-2", "contacted").await;
    w.key(
        &w.key,
        "POST",
        "/v1/contactability",
        Some(json!({"identifiers":[{"kind":"email","value":EMAIL}]})),
    )
    .await;
    // The one API route that carries an identifier in its URL (FTC-P06-B2-S1, S3).
    let (status, found) = w
        .key(
            &w.key,
            "GET",
            "/v1/profiles?identifier_kind=email&identifier=privatemarker%40markerco.example.com",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["items"][0]["id"], person["id"]);
    let (_, segment) = w
        .key(&o.defs, "POST", "/v1/segments", Some(json!({"name":"Log","rule":{"attribute":{"key":"note","op":"eq","value":ATTRIBUTE}}})))
        .await;
    let (_, count) = w
        .key(
            &w.key,
            "GET",
            &format!("/v1/segments/{}/count", id(&segment)),
            None,
        )
        .await;
    assert_eq!(count["count"], 1);
    let token = o.token_for(&person, "email", EMAIL).await;
    let (_, link) = o
        .prospect(&org, &w.c.ad, "https://shop.merchant.com/offer")
        .await;
    o.age(&link, 600).await;
    o.click(link["code"].as_str().unwrap(), &[]).await;
    assert_eq!(
        w.user("GET", &format!("{pp}/export"), None).await.0,
        StatusCode::OK
    );
    o.page("POST", &token, Some("confirm=1")).await;
    let erased = erase(w, uuid(&person["id"]), "?suppress_identifiers=true").await;
    assert_eq!(erased.0, StatusCode::ACCEPTED);
    erase(w, uuid(&org["id"]), "").await;
    maintain(w, w.c.f.upstream.company.0).await;
    let log = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
    // The boundary's request span and per-request line are captured too, so URLs would show if logged.
    for expected in [
        "attribution_request",
        "request completed",
        "profile_erase",
        "profile_export",
        "prospect_click",
    ] {
        assert!(log.contains(expected), "the run is captured: {expected}");
    }
    for marker in [
        EMAIL,
        "privatemarker",
        "markerco",
        DOMAIN,
        "markercorp",
        "38640111222",
        NAME,
        ATTRIBUTE,
        PROPERTY,
        TAG,
    ] {
        assert!(!log.contains(marker), "log carries {marker}");
    }
    o.close().await;
}
