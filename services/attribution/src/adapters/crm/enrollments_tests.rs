//! Stages, enrollments, stage movement and history over the production router.
use super::crm_tests::{Crm, join_all};
use super::*;
use crate::adapters::crm::enrollments as en;
use chrono::Duration as Days;
use serde_json::{Value, json};

struct En {
    w: Crm,
    defs: String,
    writer: String,
}

fn ago(minutes: i64) -> String {
    (Utc::now() - Days::minutes(minutes)).to_rfc3339()
}
fn code(result: &(StatusCode, Value)) -> (StatusCode, Option<&str>) {
    (result.0, result.1["code"].as_str())
}
fn id(v: &Value) -> &str {
    v["id"].as_str().unwrap()
}

impl En {
    async fn new() -> Self {
        let w = Crm::new().await;
        let store = w.store().clone();
        let defs = Crm::issue(&w.c, &store, &["definitions:write"]).await;
        let writer = Crm::issue(&w.c, &store, &["activities:write"]).await;
        Self { w, defs, writer }
    }
    fn campaign(&self) -> &str {
        id(&self.w.c.campaign)
    }
    fn stages_path(&self, campaign: &str) -> String {
        format!("/v1/campaigns/{campaign}/stages")
    }
    async fn stages(
        &self,
        campaign: &str,
        stages: &[&str],
        finals: &[&str],
    ) -> (StatusCode, Value) {
        let path = self.stages_path(campaign);
        let (_, current) = self.w.key(&self.defs, "GET", &path, None).await;
        self.w
            .key(
                &self.defs,
                "PUT",
                &path,
                Some(json!({"revision":current["revision"],"stages":stages,"final_stages":finals})),
            )
            .await
    }
    /// The default funnel on the fixture campaign, with one activity type per stage.
    async fn funnel(&self) {
        let (status, body) = self
            .stages(
                self.campaign(),
                &["contacted", "replied", "meeting", "won", "lost"],
                &["won", "lost"],
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        for stage in [
            "contacted",
            "replied",
            "meeting",
            "won",
            "lost",
            "elsewhere",
        ] {
            let (status, body) = self
                .w
                .key(&self.defs, "POST", "/v1/activity-types", Some(json!({"name":format!("step.{stage}"),"channel":"email","direction":"outbound","stage":stage})))
                .await;
            assert!(status.is_success(), "{body}");
        }
        self.w
            .key(
                &self.defs,
                "POST",
                "/v1/activity-types",
                Some(json!({"name":"step.plain","channel":"email","direction":"outbound"})),
            )
            .await;
    }
    async fn enroll(&self, body: Value) -> (StatusCode, Value) {
        self.w
            .key(&self.w.key, "POST", "/v1/enrollments", Some(body))
            .await
    }
    async fn enrolled(&self, profile: &Value) -> Value {
        let (status, body) = self
            .enroll(json!({"campaign_id":self.campaign(),"profile_id":profile["id"]}))
            .await;
        assert!(status.is_success(), "{body}");
        body
    }
    async fn act(&self, profile: &Value, key: &str, stage: &str) -> (StatusCode, Value) {
        self.act_at(profile, key, stage, ago(5)).await
    }
    async fn act_at(
        &self,
        profile: &Value,
        key: &str,
        stage: &str,
        at: String,
    ) -> (StatusCode, Value) {
        self.w
            .key(&self.writer, "POST", "/v1/activities", Some(json!({"activity_key":key,"profile_id":profile["id"],"type":format!("step.{stage}"),"occurred_at":at,"campaign_id":self.campaign()})))
            .await
    }
    async fn current(&self, enrollment: &str) -> Value {
        let (status, body) = self
            .w
            .key(
                &self.w.key,
                "GET",
                &format!("/v1/enrollments/{enrollment}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }
    async fn of(&self, profile: &Value) -> Option<Value> {
        let (_, page) = self
            .w
            .key(
                &self.w.key,
                "GET",
                &format!(
                    "/v1/enrollments?campaign_id={}&profile_id={}",
                    self.campaign(),
                    id(profile)
                ),
                None,
            )
            .await;
        page["items"].as_array().unwrap().first().cloned()
    }
    async fn history_rows(&self, enrollment: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM attribution_enrollment_stage_changes WHERE enrollment_id=$1",
        )
        .bind(Uuid::parse_str(enrollment).unwrap())
        .fetch_one(self.w.pool())
        .await
        .unwrap()
    }
    async fn suppress(&self, kind: &str, value: &str) -> Value {
        let (status, body) = self
            .w
            .key(
                &self.w.key,
                "POST",
                "/v1/suppressions",
                Some(json!({"kind":kind,"value":value,"reason":"asked"})),
            )
            .await;
        assert!(status.is_success(), "{body}");
        body
    }
    async fn maintain(&self) -> crate::adapters::retention::Progress {
        let policy = self.w.c.f._database.config().retention;
        crate::adapters::retention::batch(self.w.pool(), self.w.c.f.upstream.company.0, policy)
            .await
            .unwrap()
    }
    async fn close(self) {
        chains_are_unbroken(self.w.pool()).await;
        self.w.c.f.close().await;
    }
}

/// Every enrollment's history is an unbroken chain: the first row is its creation
/// from no stage, each `from_stage` equals the previous `to_stage`, and the last
/// `to_stage` is the current stage.
async fn chains_are_unbroken(pool: &sqlx::PgPool) {
    let enrollments: Vec<(Uuid, Option<String>)> =
        sqlx::query_as("SELECT id,stage FROM attribution_enrollments")
            .fetch_all(pool)
            .await
            .unwrap();
    for (enrollment, stage) in enrollments {
        let rows: Vec<(Option<String>, Option<String>, String)> = sqlx::query_as(
            "SELECT from_stage,to_stage,cause FROM attribution_enrollment_stage_changes WHERE enrollment_id=$1 ORDER BY seq",
        )
        .bind(enrollment)
        .fetch_all(pool)
        .await
        .unwrap();
        assert_eq!(
            rows[0].2, "enrollment",
            "{enrollment}: first row is the creation"
        );
        assert_eq!(rows[0].0, None);
        for pair in rows.windows(2) {
            assert_eq!(pair[1].0, pair[0].1, "{enrollment}: chain broken {rows:?}");
            assert_ne!(
                pair[1].0, pair[1].1,
                "{enrollment}: a row that changes nothing {rows:?}"
            );
        }
        let mut stages: Vec<String> = rows.iter().filter_map(|r| r.1.clone()).collect();
        stages.sort();
        stages.dedup();
        let entered: Vec<String> = sqlx::query_scalar(
            "SELECT stage FROM attribution_enrollment_stages_entered WHERE enrollment_id=$1 ORDER BY stage",
        )
        .bind(enrollment)
        .fetch_all(pool)
        .await
        .unwrap();
        assert_eq!(
            entered, stages,
            "{enrollment}: entered stages are the history's stages, once"
        );
        assert_eq!(
            rows.last().unwrap().1,
            stage,
            "{enrollment}: chain ends at the current stage"
        );
    }
}

#[tokio::test]
async fn attribution_enrollments_stage_lists_validation_revision_and_removal() {
    let e = En::new().await;
    let path = e.stages_path(e.campaign());
    let (status, empty) = e.w.key(&e.defs, "GET", &path, None).await;
    assert_eq!(
        (status, &empty["stages"], &empty["revision"]),
        (StatusCode::OK, &json!([]), &json!(1))
    );
    let put = |body: Value| e.w.key(&e.defs, "PUT", &path, Some(body));
    for (body, expected) in [
        (
            json!({"revision":1,"stages":["a","stopped"]}),
            "stage_reserved",
        ),
        (
            json!({"revision":1,"stages":["a"],"final_stages":["stopped"]}),
            "stage_reserved",
        ),
        (json!({"revision":1,"stages":["a","a"]}), "stages_invalid"),
        (json!({"revision":1,"stages":["Bad"]}), "stages_invalid"),
        (
            json!({"revision":1,"stages":["a"],"final_stages":["b"]}),
            "stages_invalid",
        ),
        (
            json!({"revision":1,"stages":(0..33).map(|i| format!("s{i}")).collect::<Vec<_>>()}),
            "stages_invalid",
        ),
    ] {
        assert_eq!(
            code(&put(body).await),
            (StatusCode::BAD_REQUEST, Some(expected))
        );
    }
    let (status, v2) = put(json!({"revision":1,"stages":["contacted","replied","won","lost"],"final_stages":["lost","won"]})).await;
    assert_eq!(status, StatusCode::OK, "{v2}");
    assert_eq!(
        (&v2["final_stages"], &v2["revision"]),
        (&json!(["won", "lost"]), &json!(2))
    );
    // An identical list is returned unchanged whatever the revision (natural retry).
    let (status, again) = put(json!({"revision":1,"stages":["contacted","replied","won","lost"],"final_stages":["won","lost"]})).await;
    assert_eq!((status, &again["revision"]), (StatusCode::OK, &json!(2)));
    assert_eq!(
        code(&put(json!({"revision":1,"stages":["contacted"]})).await),
        (StatusCode::CONFLICT, Some("stale_revision"))
    );
    // Reorder, append and finality changes are allowed.
    let (status, v3) = put(json!({"revision":2,"stages":["replied","contacted","won","lost","meeting"],"final_stages":["won"]})).await;
    assert_eq!((status, &v3["revision"]), (StatusCode::OK, &json!(3)));
    // Removing a stage an enrollment holds is refused; once released, allowed.
    let profile = e.w.person("ana@shop.com").await;
    let enrollment = e.enrolled(&profile).await;
    let (status, moved) =
        e.w.key(
            &e.w.key,
            "PATCH",
            &format!("/v1/enrollments/{}", id(&enrollment)),
            Some(json!({"revision":1,"stage":"meeting"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert_eq!(
        code(&put(json!({"revision":3,"stages":["replied","contacted","won","lost"]})).await),
        (StatusCode::CONFLICT, Some("stage_in_use"))
    );
    e.w.key(
        &e.w.key,
        "PATCH",
        &format!("/v1/enrollments/{}", id(&enrollment)),
        Some(json!({"revision":2,"stage":"won"})),
    )
    .await;
    let (status, v4) = put(
        json!({"revision":3,"stages":["replied","contacted","won","lost"],"final_stages":["won"]}),
    )
    .await;
    assert_eq!((status, &v4["revision"]), (StatusCode::OK, &json!(4)));
    // Access: definitions key and signed-in reader read; only a definitions key or a manager writes.
    let other = Crm::issue(&e.w.c, e.w.store(), &["profiles:write", "profiles:read"]).await;
    assert_eq!(
        e.w.key(&other, "GET", &path, None).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        e.w.key(
            &other,
            "PUT",
            &path,
            Some(json!({"revision":4,"stages":[]}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    e.w.c.f.upstream.mode.store(3, Ordering::Release);
    assert_eq!(e.w.user("GET", &path, None).await.0, StatusCode::OK);
    assert_eq!(
        e.w.user("PUT", &path, Some(json!({"revision":4,"stages":[]})))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    e.w.c.f.upstream.mode.store(0, Ordering::Release);
    let (status, by_user) = e.w.user("PUT", &path, Some(json!({"revision":4,"stages":["replied","contacted","won","lost","new_one"],"final_stages":["won"]}))).await;
    assert_eq!((status, &by_user["revision"]), (StatusCode::OK, &json!(5)));
    let second = e.w.second_store().await;
    let other_defs = Crm::issue(&e.w.c, &second["id"], &["definitions:write"]).await;
    assert_eq!(
        e.w.key(&other_defs, "GET", &path, None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        e.w.key(
            &other_defs,
            "PUT",
            &path,
            Some(json!({"revision":5,"stages":[]}))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        e.w.key(
            &e.defs,
            "GET",
            &e.stages_path(&Uuid::new_v4().to_string()),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let audits: i64 =
        sqlx::query_scalar("SELECT count(*) FROM attribution_audit WHERE action='campaign.stages'")
            .fetch_one(e.w.pool())
            .await
            .unwrap();
    assert_eq!(audits, 4, "one per change, none for the identical retry");
    e.close().await;
}

#[tokio::test]
async fn attribution_enrollments_creation_variants_idempotency_and_scope() {
    let e = En::new().await;
    let f = &e.w.c.f;
    let disabled = change(f, "POST", "/v1/ads", json!({"store_id":e.w.store(),"campaign_id":e.campaign(),"name":"Off","advertised_product_id":null})).await;
    change(
        f,
        "PATCH",
        &path("ads", &disabled),
        json!({"enabled":false}),
    )
    .await;
    let sibling = change(
        f,
        "POST",
        "/v1/campaigns",
        json!({"store_id":e.w.store(),"name":"Sibling"}),
    )
    .await;
    let sibling_ad = change(f, "POST", "/v1/ads", json!({"store_id":e.w.store(),"campaign_id":sibling["id"],"name":"S","advertised_product_id":null})).await;
    let second = e.w.second_store().await;
    let foreign = change(
        f,
        "POST",
        "/v1/campaigns",
        json!({"store_id":second["id"],"name":"Foreign"}),
    )
    .await;
    let ana = e.w.person("ana@shop.com").await;
    let base = |extra: Value| {
        let mut b = json!({"campaign_id":e.campaign(),"profile_id":ana["id"]});
        b.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        b
    };
    for (body, status, expected) in [
        (
            base(json!({"ad_id":id(&e.w.c.ad),"assign_variant":true})),
            StatusCode::BAD_REQUEST,
            "variant_invalid",
        ),
        (
            base(json!({"ad_id":id(&disabled)})),
            StatusCode::BAD_REQUEST,
            "ad_invalid",
        ),
        (
            base(json!({"ad_id":id(&sibling_ad)})),
            StatusCode::BAD_REQUEST,
            "ad_invalid",
        ),
        (
            base(json!({"campaign_id":id(&foreign)})),
            StatusCode::BAD_REQUEST,
            "campaign_invalid",
        ),
        (
            base(json!({"campaign_id":Uuid::new_v4()})),
            StatusCode::BAD_REQUEST,
            "campaign_invalid",
        ),
        (
            base(json!({"profile_id":Uuid::new_v4()})),
            StatusCode::NOT_FOUND,
            "not_found",
        ),
    ] {
        let result = e.enroll(body).await;
        assert_eq!(result.0, status, "{expected} {}", result.1);
        if status == StatusCode::BAD_REQUEST {
            assert_eq!(result.1["code"], expected);
        }
    }
    assert_eq!(e.w.count("attribution_enrollments").await, 0);
    let (status, named) = e.enroll(base(json!({"ad_id":id(&e.w.c.ad)}))).await;
    assert_eq!(status, StatusCode::CREATED, "{named}");
    assert_eq!(
        (&named["ad_id"], &named["stage"], &named["final"]),
        (&e.w.c.ad["id"], &Value::Null, &json!(false))
    );
    assert_eq!(
        (named["actor_kind"].as_str(), &named["revision"]),
        (Some("merchant"), &json!(1))
    );
    // A repeat returns the enrollment unchanged, whatever it asks for.
    let (status, repeat) = e.enroll(base(json!({"assign_variant":true}))).await;
    assert_eq!((status, &repeat), (StatusCode::OK, &named));
    // No variant; assignment with no enabled ad gives none.
    let bob = e.w.person("bob@shop.com").await;
    let (_, plain) = e
        .enroll(json!({"campaign_id":e.campaign(),"profile_id":bob["id"]}))
        .await;
    assert!(plain["ad_id"].is_null());
    change(
        f,
        "PATCH",
        &path("ads", &sibling_ad),
        json!({"enabled":false}),
    )
    .await;
    let (status, none) = e
        .enroll(json!({"campaign_id":id(&sibling),"profile_id":bob["id"],"assign_variant":true}))
        .await;
    assert_eq!(
        (status, none["ad_id"].is_null()),
        (StatusCode::CREATED, true)
    );
    // A suppressed profile is enrolled at `stopped`.
    let gone = e.w.person("gone@shop.com").await;
    e.suppress("email", "gone@shop.com").await;
    let (status, stopped) = e
        .enroll(json!({"campaign_id":e.campaign(),"profile_id":gone["id"]}))
        .await;
    assert_eq!(
        (status, stopped["stage"].as_str(), &stopped["final"]),
        (StatusCode::CREATED, Some("stopped"), &json!(true))
    );
    // A signed-in manager enrolls; keys and users without the permission cannot.
    let cy = e.w.person("cy@shop.com").await;
    let (status, by_user) =
        e.w.user(
            "POST",
            "/v1/enrollments",
            Some(json!({"store_id":e.w.store(),"campaign_id":e.campaign(),"profile_id":cy["id"]})),
        )
        .await;
    assert_eq!(
        (status, by_user["actor_kind"].as_str()),
        (StatusCode::CREATED, Some("user"))
    );
    let reader = Crm::issue(&e.w.c, e.w.store(), &["profiles:read"]).await;
    for key in [&e.defs, &e.writer, &reader] {
        assert_eq!(
            e.w.key(key, "POST", "/v1/enrollments", Some(base(json!({}))))
                .await
                .0,
            StatusCode::FORBIDDEN
        );
    }
    e.w.c.f.upstream.mode.store(3, Ordering::Release);
    assert_eq!(
        e.w.user(
            "POST",
            "/v1/enrollments",
            Some(json!({"store_id":e.w.store(),"campaign_id":e.campaign(),"profile_id":ana["id"]}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    e.w.c.f.upstream.mode.store(0, Ordering::Release);
    let mut named_store = base(json!({}));
    named_store["store_id"] = second["id"].clone();
    assert_eq!(
        e.enroll(named_store).await.0,
        StatusCode::NOT_FOUND,
        "a key cannot name another store"
    );
    assert_eq!(e.w.count("attribution_enrollments").await, 5);
    assert_eq!(
        e.w.count("attribution_enrollment_stage_changes").await,
        5,
        "one creation row each"
    );
    e.close().await;
}

#[tokio::test]
async fn attribution_enrollments_competing_enrollments_of_one_profile_end_with_one() {
    let e = En::new().await;
    for name in ["B", "C"] {
        change(&e.w.c.f, "POST", "/v1/ads", json!({"store_id":e.w.store(),"campaign_id":e.campaign(),"name":name,"advertised_product_id":null})).await;
    }
    let ana = e.w.person("ana@shop.com").await;
    let body = json!({"campaign_id":e.campaign(),"profile_id":ana["id"],"assign_variant":true});
    let results = join_all((0..8).map(|_| e.enroll(body.clone())).collect()).await;
    let distinct: std::collections::BTreeSet<(String, String)> = results
        .iter()
        .map(|(s, b)| {
            assert!(s.is_success(), "{s} {b}");
            (id(b).to_owned(), b["ad_id"].as_str().unwrap().to_owned())
        })
        .collect();
    assert_eq!(
        distinct.len(),
        1,
        "one enrollment, one variant: {distinct:?}"
    );
    assert_eq!(
        results
            .iter()
            .filter(|(s, _)| *s == StatusCode::CREATED)
            .count(),
        1
    );
    assert_eq!(e.w.count("attribution_enrollments").await, 1);
    assert_eq!(e.w.count("attribution_enrollment_stage_changes").await, 1);
    e.close().await;
}

/// The production assignment with a seeded source over real ads: 3 enabled, 1
/// disabled. Chi-square for 2 degrees of freedom stays below 13.8 (p ≈ 0.001).
#[tokio::test]
async fn attribution_enrollments_variant_assignment_is_uniform_and_skips_disabled() {
    let e = En::new().await;
    let f = &e.w.c.f;
    let mut enabled = vec![Uuid::parse_str(id(&e.w.c.ad)).unwrap()];
    for name in ["B", "C"] {
        let ad = change(f, "POST", "/v1/ads", json!({"store_id":e.w.store(),"campaign_id":e.campaign(),"name":name,"advertised_product_id":null})).await;
        enabled.push(Uuid::parse_str(id(&ad)).unwrap());
    }
    let off = change(f, "POST", "/v1/ads", json!({"store_id":e.w.store(),"campaign_id":e.campaign(),"name":"Off","advertised_product_id":null})).await;
    change(f, "PATCH", &path("ads", &off), json!({"enabled":false})).await;
    let none = change(
        f,
        "POST",
        "/v1/campaigns",
        json!({"store_id":e.w.store(),"name":"Empty"}),
    )
    .await;
    let none_ad = change(f, "POST", "/v1/ads", json!({"store_id":e.w.store(),"campaign_id":none["id"],"name":"X","advertised_product_id":null})).await;
    change(f, "PATCH", &path("ads", &none_ad), json!({"enabled":false})).await;
    let company = f.upstream.company;
    let campaign = Uuid::parse_str(e.campaign()).unwrap();
    let mut state: u64 = 0x5eed_f7c0_0303;
    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let mut tx = e.w.pool().begin().await.unwrap();
    let mut counts = std::collections::BTreeMap::new();
    let draws = 12_000;
    for _ in 0..draws {
        let r = ((next() as u128) << 64) | next() as u128;
        let ad = en::assign_variant(&mut tx, company, e.w.store_id(), campaign, r)
            .await
            .unwrap()
            .unwrap();
        *counts.entry(ad).or_insert(0u32) += 1;
    }
    assert!(
        !counts.contains_key(&Uuid::parse_str(id(&off)).unwrap()),
        "never the disabled ad"
    );
    assert_eq!(counts.keys().copied().collect::<Vec<_>>(), {
        let mut s = enabled.clone();
        s.sort();
        s
    });
    let expected = draws as f64 / 3.0;
    let chi: f64 = counts
        .values()
        .map(|&c| (c as f64 - expected).powi(2) / expected)
        .sum();
    assert!(chi < 13.8, "{counts:?} chi={chi}");
    let empty = Uuid::parse_str(id(&none)).unwrap();
    assert_eq!(
        en::assign_variant(&mut tx, company, e.w.store_id(), empty, 42)
            .await
            .unwrap(),
        None
    );
    tx.rollback().await.unwrap();
    e.close().await;
}

#[tokio::test]
async fn attribution_enrollments_read_filters_cursor_and_scope() {
    let e = En::new().await;
    e.funnel().await;
    let profiles = [
        e.w.person("a@shop.com").await,
        e.w.person("b@shop.com").await,
        e.w.person("c@shop.com").await,
    ];
    for (i, p) in profiles.iter().enumerate() {
        e.enroll(json!({"campaign_id":e.campaign(),"profile_id":p["id"],"ad_id": if i == 0 { e.w.c.ad["id"].clone() } else { Value::Null }})).await;
    }
    e.act(&profiles[0], "a1", "replied").await;
    e.act(&profiles[0], "a2", "meeting").await;
    e.act(&profiles[1], "b1", "replied").await;
    let other = change(
        &e.w.c.f,
        "POST",
        "/v1/campaigns",
        json!({"store_id":e.w.store(),"name":"Other"}),
    )
    .await;
    e.enroll(json!({"campaign_id":id(&other),"profile_id":profiles[2]["id"]}))
        .await;
    let count = |q: String| {
        let e = &e;
        async move {
            let (status, body) = e.w.key(&e.w.key, "GET", &q, None).await;
            assert_eq!(status, StatusCode::OK, "{q} {body}");
            body["items"].as_array().unwrap().len()
        }
    };
    let c = e.campaign();
    assert_eq!(count("/v1/enrollments".into()).await, 4);
    assert_eq!(count(format!("/v1/enrollments?campaign_id={c}")).await, 3);
    assert_eq!(
        count(format!("/v1/enrollments?campaign_id={c}&stage=replied")).await,
        1
    );
    assert_eq!(
        count(format!(
            "/v1/enrollments?campaign_id={c}&entered_stage=replied"
        ))
        .await,
        2,
        "the one now at meeting entered replied"
    );
    assert_eq!(
        count(format!(
            "/v1/enrollments?campaign_id={c}&entered_stage=meeting"
        ))
        .await,
        1
    );
    for q in ["stage=replied", "entered_stage=meeting"] {
        assert_eq!(
            code(
                &e.w.key(&e.w.key, "GET", &format!("/v1/enrollments?{q}"), None)
                    .await
            ),
            (StatusCode::BAD_REQUEST, Some("campaign_required")),
            "{q}"
        );
    }
    assert_eq!(
        count(format!("/v1/enrollments?ad_id={}", id(&e.w.c.ad))).await,
        1
    );
    assert_eq!(
        count(format!("/v1/enrollments?profile_id={}", id(&profiles[2]))).await,
        2
    );
    let (_, first) =
        e.w.key(&e.w.key, "GET", "/v1/enrollments?limit=3", None)
            .await;
    let cursor = first["next_cursor"].as_str().unwrap();
    let (_, rest) =
        e.w.key(
            &e.w.key,
            "GET",
            &format!("/v1/enrollments?limit=3&cursor={cursor}"),
            None,
        )
        .await;
    let mut seen: Vec<&str> = first["items"]
        .as_array()
        .unwrap()
        .iter()
        .chain(rest["items"].as_array().unwrap())
        .map(id)
        .collect();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 4);
    assert_eq!(
        code(
            &e.w.key(
                &e.w.key,
                "GET",
                &format!("/v1/enrollments?limit=3&campaign_id={c}&cursor={cursor}"),
                None
            )
            .await
        ),
        (StatusCode::BAD_REQUEST, Some("cursor_invalid"))
    );
    assert_eq!(
        code(
            &e.w.key(&e.w.key, "GET", "/v1/enrollments?stage=Bad", None)
                .await
        ),
        (StatusCode::BAD_REQUEST, Some("stage_invalid"))
    );
    assert_eq!(
        code(&e.w.user("GET", "/v1/enrollments", None).await),
        (StatusCode::BAD_REQUEST, Some("store_required"))
    );
    assert_eq!(
        e.w.user(
            "GET",
            &format!("/v1/enrollments?store_id={}", e.w.store().as_str().unwrap()),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    // History: oldest first, paged.
    let mine = e.of(&profiles[0]).await.unwrap();
    let hist = format!("/v1/enrollments/{}/history", id(&mine));
    let (_, page) =
        e.w.key(&e.w.key, "GET", &format!("{hist}?limit=2"), None)
            .await;
    let causes: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["cause"].as_str().unwrap())
        .collect();
    assert_eq!(causes, ["enrollment", "activity"]);
    let (_, tail) =
        e.w.key(
            &e.w.key,
            "GET",
            &format!(
                "{hist}?limit=2&cursor={}",
                page["next_cursor"].as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(
        (
            tail["items"][0]["to_stage"].as_str(),
            tail["next_cursor"].is_null()
        ),
        (Some("meeting"), true)
    );
    // Entering a stage again is still one entry.
    let back = e.of(&profiles[0]).await.unwrap();
    let back_path = format!("/v1/enrollments/{}", id(&back));
    e.w.key(
        &e.w.key,
        "PATCH",
        &back_path,
        Some(json!({"revision":back["revision"],"stage":"replied"})),
    )
    .await;
    let rev = e.current(id(&back)).await["revision"].clone();
    e.w.key(
        &e.w.key,
        "PATCH",
        &back_path,
        Some(json!({"revision":rev,"stage":"meeting"})),
    )
    .await;
    assert_eq!(
        count(format!(
            "/v1/enrollments?campaign_id={c}&entered_stage=replied"
        ))
        .await,
        2
    );
    assert_eq!(
        count(format!(
            "/v1/enrollments?campaign_id={c}&entered_stage=replied&stage=meeting"
        ))
        .await,
        1
    );
    // Scope: another store's key, an activities-only key.
    let second = e.w.second_store().await;
    let reader_b = Crm::issue(&e.w.c, &second["id"], &["profiles:read"]).await;
    assert_eq!(
        e.w.key(
            &reader_b,
            "GET",
            &format!("/v1/enrollments/{}", id(&mine)),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        e.w.key(&reader_b, "GET", &hist, None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        e.w.key(&e.writer, "GET", "/v1/enrollments", None).await.0,
        StatusCode::FORBIDDEN
    );
    e.close().await;
}

#[tokio::test]
async fn attribution_enrollments_stage_moves_forward_by_activity_only() {
    let e = En::new().await;
    e.funnel().await;
    let ana = e.w.person("ana@shop.com").await;
    // Implicit enrollment: no variant, the activity's actor, creation row names the activity.
    let k1_at = ago(5);
    let (status, first) = e.act_at(&ana, "k1", "replied", k1_at.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    let enrollment = e.of(&ana).await.unwrap();
    assert_eq!(
        (
            enrollment["stage"].as_str(),
            enrollment["ad_id"].is_null(),
            enrollment["actor_kind"].as_str()
        ),
        (Some("replied"), true, Some("merchant"))
    );
    let creation: Option<Uuid> = sqlx::query_scalar(
        "SELECT activity_id FROM attribution_enrollment_stage_changes WHERE cause='enrollment'",
    )
    .fetch_one(e.w.pool())
    .await
    .unwrap();
    assert_eq!(
        creation.map(|u| u.to_string()),
        first["id"].as_str().map(String::from)
    );
    let eid = id(&enrollment).to_owned();
    assert_eq!(e.history_rows(&eid).await, 2);
    // Earlier, equal, replayed, older-with-earlier-stage, no list member, no campaign: no change.
    e.act(&ana, "k2", "contacted").await;
    e.act(&ana, "k3", "replied").await;
    assert_eq!(
        e.act_at(&ana, "k1", "replied", k1_at.clone()).await.0,
        StatusCode::OK,
        "replay"
    );
    e.act_at(&ana, "k4", "contacted", ago(60 * 24)).await;
    let (status, _) = e.act(&ana, "k5", "elsewhere").await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "a stage outside the list still stores the activity"
    );
    e.w.key(&e.writer, "POST", "/v1/activities", Some(json!({"activity_key":"k6","profile_id":ana["id"],"type":"step.won","occurred_at":ago(1)}))).await;
    e.act(&ana, "k7", "plain").await;
    assert_eq!(
        (
            e.current(&eid).await["stage"].as_str(),
            e.history_rows(&eid).await
        ),
        (Some("replied"), 2)
    );
    // Forward, including an older activity carrying a later stage: list position decides.
    e.act_at(&ana, "k8", "meeting", ago(60 * 48)).await;
    assert_eq!(e.current(&eid).await["stage"], "meeting");
    // Into a final stage, then nothing moves it.
    e.act(&ana, "k9", "lost").await;
    e.act(&ana, "k10", "won").await;
    let now = e.current(&eid).await;
    assert_eq!(
        (now["stage"].as_str(), &now["final"], &now["revision"]),
        (Some("lost"), &json!(true), &json!(4))
    );
    assert_eq!(e.history_rows(&eid).await, 4);
    // `stopped` is never left by an activity; a suppressed profile is enrolled implicitly at `stopped`.
    let gone = e.w.person("gone@shop.com").await;
    e.suppress("email", "gone@shop.com").await;
    e.act(&gone, "g1", "replied").await;
    let stopped = e.of(&gone).await.unwrap();
    assert_eq!(stopped["stage"], "stopped");
    e.act(&gone, "g2", "won").await;
    assert_eq!(
        (
            e.current(id(&stopped)).await["stage"].as_str(),
            e.history_rows(id(&stopped)).await
        ),
        (Some("stopped"), 1)
    );
    assert_eq!(
        e.w.count("attribution_activities").await,
        12,
        "every activity stored"
    );
    e.close().await;
}

#[tokio::test]
async fn attribution_enrollments_stage_manual_override_revision_and_suppression() {
    let e = En::new().await;
    e.funnel().await;
    let ana = e.w.person("ana@shop.com").await;
    let enrollment = e.enrolled(&ana).await;
    let path = format!("/v1/enrollments/{}", id(&enrollment));
    let patch = |body: Value| e.w.key(&e.w.key, "PATCH", &path, Some(body));
    let (status, v) = patch(json!({"revision":1,"stage":"won"})).await;
    assert_eq!(
        (status, &v["revision"], &v["final"]),
        (StatusCode::OK, &json!(2), &json!(true))
    );
    let (status, v) = patch(json!({"revision":2,"stage":"contacted"})).await;
    assert_eq!(
        (status, v["stage"].as_str()),
        (StatusCode::OK, Some("contacted")),
        "backwards and out of a final stage"
    );
    let (status, v) = patch(json!({"revision":1,"stage":"contacted"})).await;
    assert_eq!(
        (status, &v["revision"]),
        (StatusCode::OK, &json!(3)),
        "equal stage: unchanged before the revision check"
    );
    assert_eq!(
        code(&patch(json!({"revision":1,"stage":"replied"})).await),
        (StatusCode::CONFLICT, Some("stale_revision"))
    );
    assert_eq!(
        code(&patch(json!({"revision":3,"stage":"unknown"})).await),
        (StatusCode::BAD_REQUEST, Some("stage_invalid"))
    );
    assert_eq!(
        patch(json!({"revision":3})).await.0,
        StatusCode::BAD_REQUEST,
        "stage is required"
    );
    let (_, v) = patch(json!({"revision":3,"stage":null})).await;
    assert!(v["stage"].is_null());
    let (_, v) = patch(json!({"revision":4,"stage":"stopped"})).await;
    assert_eq!(v["stage"], "stopped");
    // While suppressed only `stopped` or a final stage may be set; after the lift, reopening works.
    let entry = e.suppress("email", "ana@shop.com").await;
    assert_eq!(
        code(&patch(json!({"revision":5,"stage":"replied"})).await),
        (StatusCode::CONFLICT, Some("profile_suppressed"))
    );
    assert_eq!(
        code(&patch(json!({"revision":5,"stage":null})).await),
        (StatusCode::CONFLICT, Some("profile_suppressed"))
    );
    let (status, v) = patch(json!({"revision":5,"stage":"lost"})).await;
    assert_eq!(
        (status, v["stage"].as_str()),
        (StatusCode::OK, Some("lost"))
    );
    assert_eq!(
        e.w.user("DELETE", &format!("/v1/suppressions/{}", id(&entry)), None)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    let (status, v) = patch(json!({"revision":6,"stage":"replied"})).await;
    assert_eq!(
        (status, v["stage"].as_str()),
        (StatusCode::OK, Some("replied"))
    );
    // Access and audit.
    let reader = Crm::issue(&e.w.c, e.w.store(), &["profiles:read"]).await;
    assert_eq!(
        e.w.key(
            &reader,
            "PATCH",
            &path,
            Some(json!({"revision":7,"stage":"won"}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let second = e.w.second_store().await;
    let writer_b = Crm::issue(&e.w.c, &second["id"], &["profiles:write"]).await;
    assert_eq!(
        e.w.key(
            &writer_b,
            "PATCH",
            &path,
            Some(json!({"revision":7,"stage":"won"}))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let manual: i64 = sqlx::query_scalar("SELECT count(*) FROM attribution_enrollment_stage_changes WHERE cause='manual' AND actor_id IS NOT NULL").fetch_one(e.w.pool()).await.unwrap();
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM attribution_audit WHERE action='enrollment.stage'",
    )
    .fetch_one(e.w.pool())
    .await
    .unwrap();
    assert_eq!((manual, audits), (6, 6));
    e.close().await;
}

#[tokio::test]
async fn attribution_enrollments_stage_exact_entry_stops_in_its_transaction() {
    let e = En::new().await;
    e.funnel().await;
    let ana = e.w.person("ana@shop.com").await;
    let open = e.enrolled(&ana).await;
    let other = change(
        &e.w.c.f,
        "POST",
        "/v1/campaigns",
        json!({"store_id":e.w.store(),"name":"Other"}),
    )
    .await;
    let (_, done) = e
        .enroll(json!({"campaign_id":id(&other),"profile_id":ana["id"]}))
        .await;
    e.stages(id(&other), &["won"], &["won"]).await;
    e.w.key(
        &e.w.key,
        "PATCH",
        &format!("/v1/enrollments/{}", id(&done)),
        Some(json!({"revision":1,"stage":"won"})),
    )
    .await;
    let bob = e.w.person("bob@shop.com").await;
    let untouched = e.enrolled(&bob).await;
    e.suppress("email", "ana@shop.com").await;
    let stopped = e.current(id(&open)).await;
    assert_eq!(
        (stopped["stage"].as_str(), &stopped["revision"]),
        (Some("stopped"), &json!(2))
    );
    assert_eq!(
        e.current(id(&done)).await["stage"],
        "won",
        "a final stage is kept"
    );
    assert!(e.current(id(&untouched)).await["stage"].is_null());
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM attribution_enrollment_stage_changes WHERE cause='suppression'",
    )
    .fetch_one(e.w.pool())
    .await
    .unwrap();
    assert_eq!(rows, 1);
    e.suppress("email", "ana@shop.com").await;
    assert_eq!(
        e.history_rows(id(&open)).await,
        2,
        "a repeated entry changes nothing"
    );
    e.close().await;
}

#[tokio::test]
async fn attribution_enrollments_stage_identifier_attached_after_the_entry_stops() {
    let e = En::new().await;
    let ana = e.w.person("ana@shop.com").await;
    let first = e.enrolled(&ana).await;
    e.suppress("phone", "+38640123456").await;
    let (status, body) = e.w.resolve(json!({"identifiers":[{"kind":"email","value":"ana@shop.com"},{"kind":"phone","value":"+38640123456"}]})).await;
    assert!(status.is_success(), "{body}");
    assert_eq!(
        e.current(id(&first)).await["stage"],
        "stopped",
        "exact entry, identifier attached later"
    );
    let bob = e.w.person("bob@shop.com").await;
    let second = e.enrolled(&bob).await;
    e.suppress("domain", "blocked-mail.com").await;
    e.w.resolve(json!({"identifiers":[{"kind":"email","value":"bob@shop.com"},{"kind":"email","value":"bob@blocked-mail.com"}]})).await;
    assert_eq!(
        e.current(id(&second)).await["stage"],
        "stopped",
        "domain entry, address attached later"
    );
    let causes: Vec<String> = sqlx::query_scalar(
        "SELECT cause FROM attribution_enrollment_stage_changes WHERE cause='suppression'",
    )
    .fetch_all(e.w.pool())
    .await
    .unwrap();
    assert_eq!(causes.len(), 2);
    e.close().await;
}

#[tokio::test]
async fn attribution_enrollments_stage_domain_entry_stopped_by_maintenance() {
    let e = En::new().await;
    e.funnel().await;
    // 160 addresses in the domain: 130 enrolled (10 at a final stage), 30 not enrolled.
    let mut enrolled = Vec::new();
    for i in 0..160 {
        let p = e.w.person(&format!("p{i:03}@bulk-mail.com")).await;
        if i < 130 {
            let en = e.enrolled(&p).await;
            if i < 10 {
                e.w.key(
                    &e.w.key,
                    "PATCH",
                    &format!("/v1/enrollments/{}", id(&en)),
                    Some(json!({"revision":1,"stage":"won"})),
                )
                .await;
            }
            enrolled.push(en);
        }
    }
    let outsider = e.enrolled(&e.w.person("x@other-mail.com").await).await;
    while e.maintain().await.rows > 0 {}
    e.suppress("domain", "bulk-mail.com").await;
    let (_, check) =
        e.w.key(
            &e.w.key,
            "POST",
            "/v1/contactability",
            Some(json!({"identifiers":[{"kind":"email","value":"p150@bulk-mail.com"}]})),
        )
        .await;
    assert_eq!(
        check["results"][0]["status"], "suppressed",
        "contactability is correct at once: {check}"
    );
    let due = || async {
        sqlx::query_scalar::<_, bool>("SELECT maintenance_due_at <= clock_timestamp() + interval '5 seconds' FROM attribution_tenants WHERE company_id=$1")
            .bind(e.w.c.f.upstream.company.0).fetch_one(e.w.pool()).await.unwrap()
    };
    assert!(due().await, "a domain entry makes maintenance due now");
    let pending = || async {
        sqlx::query_scalar::<_, bool>(
            "SELECT stop_pending FROM attribution_suppressions WHERE kind='domain'",
        )
        .fetch_one(e.w.pool())
        .await
        .unwrap()
    };
    let mut passes = 0;
    while pending().await {
        e.maintain().await;
        passes += 1;
        assert!(due().await, "rescheduled within seconds while pending");
        if passes == 1 {
            let after: Option<String> = sqlx::query_scalar(
                "SELECT stop_after FROM attribution_suppressions WHERE kind='domain'",
            )
            .fetch_one(e.w.pool())
            .await
            .unwrap();
            assert_eq!(
                after.as_deref(),
                Some("p099@bulk-mail.com"),
                "the first pass read 100 addresses and records where it stopped"
            );
        }
        assert!(passes < 20);
    }
    assert_eq!(passes, 2, "160 addresses at 100 per pass");
    for (i, en) in enrolled.iter().enumerate() {
        let stage = e.current(id(en)).await["stage"].clone();
        assert_eq!(
            stage,
            if i < 10 {
                json!("won")
            } else {
                json!("stopped")
            },
            "{i}"
        );
    }
    assert!(e.current(id(&outsider)).await["stage"].is_null());
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM attribution_enrollment_stage_changes WHERE cause='suppression'",
    )
    .fetch_one(e.w.pool())
    .await
    .unwrap();
    assert_eq!(rows, 120);
    // F6: a pending domain with more than a pass's worth of addresses and no open
    // enrollment still keeps maintenance due within seconds.
    for i in 0..120 {
        e.w.person(&format!("q{i:03}@quiet-mail.com")).await;
    }
    e.suppress("domain", "quiet-mail.com").await;
    e.maintain().await;
    let quiet_pending: bool = sqlx::query_scalar(
        "SELECT stop_pending FROM attribution_suppressions WHERE value='quiet-mail.com'",
    )
    .fetch_one(e.w.pool())
    .await
    .unwrap();
    assert!(
        quiet_pending && due().await,
        "pending entry with nothing to stop is revisited at batch pace"
    );
    // Lifting a pending entry ends its passes and reopens nothing.
    let lifted = e.suppress("domain", "lift-mail.com").await;
    let late = e.enrolled(&e.w.person("z@lift-mail.com").await).await;
    assert_eq!(
        e.current(id(&late)).await["stage"],
        "stopped",
        "enrolled at stopped while the entry exists"
    );
    assert_eq!(
        e.w.user("DELETE", &format!("/v1/suppressions/{}", id(&lifted)), None)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    while e.maintain().await.rows > 0 {}
    let left: i64 =
        sqlx::query_scalar("SELECT count(*) FROM attribution_suppressions WHERE stop_pending")
            .fetch_one(e.w.pool())
            .await
            .unwrap();
    assert_eq!(left, 0);
    assert_eq!(
        e.current(id(&late)).await["stage"],
        "stopped",
        "lifting reopens nothing"
    );
    e.close().await;
}

#[tokio::test]
async fn attribution_enrollments_stage_competing_activities_end_at_latest_position() {
    let e = En::new().await;
    e.funnel().await;
    for round in 0..4 {
        let p = e.w.person(&format!("r{round}@shop.com")).await;
        let mut order = [
            "contacted",
            "replied",
            "meeting",
            "contacted",
            "replied",
            "meeting",
            "replied",
            "contacted",
        ];
        order.rotate_left((round * 3) % 8);
        let keys: Vec<String> = (0..order.len()).map(|i| format!("r{round}-{i}")).collect();
        let results = join_all(
            order
                .iter()
                .zip(&keys)
                .map(|(s, k)| e.act(&p, k, s))
                .collect(),
        )
        .await;
        assert!(
            results.iter().all(|(s, _)| *s == StatusCode::CREATED),
            "{results:?}"
        );
        let en = e.of(&p).await.unwrap();
        assert_eq!(
            en["stage"], "meeting",
            "round {round}: the latest list position wins"
        );
        assert!(
            e.history_rows(id(&en)).await <= 4,
            "creation plus at most three forward moves"
        );
    }
    assert_eq!(
        e.w.count("attribution_enrollments").await,
        4,
        "one implicit enrollment per profile"
    );
    e.close().await;
}

#[tokio::test]
async fn attribution_enrollments_stage_entry_racing_an_activity() {
    let e = En::new().await;
    e.funnel().await;
    for round in 0..8 {
        let email = format!("race{round}@shop.com");
        let p = e.w.person(&email).await;
        let en = e.enrolled(&p).await;
        let stage = if round % 2 == 0 { "won" } else { "meeting" };
        let entry = e.w.key(
            &e.w.key,
            "POST",
            "/v1/suppressions",
            Some(json!({"kind":"email","value":email,"reason":"asked"})),
        );
        let key = format!("race{round}");
        let activity = e.act(&p, &key, stage);
        let ((es, eb), (as_, ab)) = tokio::join!(entry, activity);
        assert!(es.is_success() && as_.is_success(), "{eb} {ab}");
        let causes: Vec<String> = sqlx::query_scalar("SELECT cause FROM attribution_enrollment_stage_changes WHERE enrollment_id=$1 ORDER BY seq")
            .bind(Uuid::parse_str(id(&en)).unwrap()).fetch_all(e.w.pool()).await.unwrap();
        let now = e.current(id(&en)).await["stage"].clone();
        if stage == "won" && now == "won" {
            assert_eq!(
                causes,
                ["enrollment", "activity"],
                "the final activity committed first"
            );
        } else {
            assert_eq!(now, "stopped", "round {round}: {causes:?}");
            assert_eq!(causes.last().unwrap(), "suppression");
        }
    }
    e.close().await;
}

#[tokio::test]
async fn attribution_enrollments_history_every_path_writes_exactly_one_row() {
    let e = En::new().await;
    e.funnel().await;
    let ana = e.w.person("ana@shop.com").await;
    let en = e.enrolled(&ana).await;
    let eid = id(&en).to_owned();
    let path = format!("/v1/enrollments/{eid}");
    let steps: Vec<(&str, i64)> = vec![("create", 1)];
    let mut expected = steps[0].1;
    assert_eq!(e.history_rows(&eid).await, expected);
    let h1_at = ago(5);
    e.act_at(&ana, "h1", "contacted", h1_at.clone()).await;
    expected += 1;
    assert_eq!(e.history_rows(&eid).await, expected, "activity move");
    e.act(&ana, "h2", "contacted").await;
    assert_eq!(
        e.act_at(&ana, "h1", "contacted", h1_at.clone()).await.0,
        StatusCode::OK
    );
    assert_eq!(
        e.history_rows(&eid).await,
        expected,
        "equal and replay: none"
    );
    e.w.key(
        &e.w.key,
        "PATCH",
        &path,
        Some(json!({"revision":2,"stage":"meeting"})),
    )
    .await;
    expected += 1;
    assert_eq!(e.history_rows(&eid).await, expected, "manual");
    e.w.key(
        &e.w.key,
        "PATCH",
        &path,
        Some(json!({"revision":3,"stage":"meeting"})),
    )
    .await;
    assert_eq!(e.history_rows(&eid).await, expected, "equal manual: none");
    e.suppress("email", "ana@shop.com").await;
    expected += 1;
    assert_eq!(e.history_rows(&eid).await, expected, "suppression");
    e.act(&ana, "h3", "won").await;
    assert_eq!(e.history_rows(&eid).await, expected, "refused move: none");
    let changed: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as("SELECT cause,from_stage,to_stage FROM attribution_enrollment_stage_changes WHERE enrollment_id=$1 ORDER BY seq")
        .bind(Uuid::parse_str(&eid).unwrap()).fetch_all(e.w.pool()).await.unwrap();
    assert_eq!(
        changed,
        vec![
            ("enrollment".into(), None, None),
            ("activity".into(), None, Some("contacted".into())),
            (
                "manual".into(),
                Some("contacted".into()),
                Some("meeting".into())
            ),
            (
                "suppression".into(),
                Some("meeting".into()),
                Some("stopped".into())
            ),
        ]
    );
    e.close().await;
}

#[tokio::test]
async fn attribution_enrollments_lifecycle_deleted_company_refused_and_purged() {
    let e = En::new().await;
    e.funnel().await;
    let ana = e.w.person("ana@shop.com").await;
    let en = e.enrolled(&ana).await;
    e.act(&ana, "l1", "replied").await;
    e.w.c.f.upstream.mode.store(5, Ordering::Release);
    e.w.c
        .f
        .service
        .refresh(e.w.c.f.upstream.company, None)
        .await
        .unwrap();
    assert!(
        !e.enroll(json!({"campaign_id":e.campaign(),"profile_id":ana["id"]}))
            .await
            .0
            .is_success()
    );
    assert!(
        !e.w.key(
            &e.w.key,
            "GET",
            &format!("/v1/enrollments/{}/history", id(&en)),
            None
        )
        .await
        .0
        .is_success()
    );
    assert!(
        !e.w.key(&e.defs, "GET", &e.stages_path(e.campaign()), None)
            .await
            .0
            .is_success()
    );
    let mut calls = 0;
    while !e.maintain().await.purged {
        calls += 1;
        assert!(calls < 40);
    }
    for table in [
        "attribution_enrollments",
        "attribution_enrollment_stage_changes",
    ] {
        assert_eq!(e.w.count(table).await, 0, "{table}");
    }
    e.w.c.f.close().await;
}
