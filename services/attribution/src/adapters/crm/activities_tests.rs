//! Activity types and activities over the production router and PostgreSQL.
use super::crm_tests::{Crm, join_all, profile_path, send};
use super::*;
use crate::adapters::crm::activities as acts;
use crate::application::crm::activities::ActivityWrite;
use chrono::Duration as Days;
use serde_json::{Value, json};

struct Act {
    w: Crm,
    defs: String,
    writer: String,
    reader: String,
}

fn ago(minutes: i64) -> String {
    (Utc::now() - Days::minutes(minutes)).to_rfc3339()
}

fn email_type() -> Value {
    json!({"name":"email.sent","channel":"email","direction":"outbound","properties":[
        {"name":"subject","type":"string","required":true},
        {"name":"template","type":"string","max_length":40},
        {"name":"score","type":"number"},
        {"name":"opened_link","type":"boolean"},
        {"name":"scheduled_for","type":"timestamp"}]})
}

impl Act {
    async fn new() -> Self {
        let w = Crm::new().await;
        let store = w.store().clone();
        let defs = Crm::issue(&w.c, &store, &["definitions:write"]).await;
        let writer = Crm::issue(&w.c, &store, &["activities:write"]).await;
        let reader = Crm::issue(&w.c, &store, &["profiles:read"]).await;
        Self {
            w,
            defs,
            writer,
            reader,
        }
    }
    async fn declare(&self, body: Value) -> (StatusCode, Value) {
        self.w
            .key(&self.defs, "POST", "/v1/activity-types", Some(body))
            .await
    }
    async fn record(&self, body: Value) -> (StatusCode, Value) {
        self.w
            .key(&self.writer, "POST", "/v1/activities", Some(body))
            .await
    }
    async fn count(&self) -> i64 {
        self.w.count("attribution_activities").await
    }
    async fn email(&self, profile: &Value, key: &str) -> (StatusCode, Value) {
        self.record(json!({"activity_key":key,"profile_id":profile["id"],"type":"email.sent","occurred_at":ago(5),"properties":{"subject":"Hello"}}))
            .await
    }
}

fn code(result: &(StatusCode, Value)) -> (StatusCode, Option<&str>) {
    (result.0, result.1["code"].as_str())
}

#[tokio::test]
async fn attribution_activity_types_validation_scope_and_natural_retry() {
    let a = Act::new().await;
    let (status, first) = a.declare(email_type()).await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    assert_eq!(first["revision"], 1);
    assert_eq!(
        first["properties"][0]["name"], "opened_link",
        "sorted by name"
    );
    assert_eq!(
        first["properties"][3]["max_length"], 2000,
        "string bound defaulted"
    );
    assert_eq!(first["properties"][4]["max_length"], 40);
    // The identical definition, in another order, is the same type.
    let mut shuffled = email_type();
    shuffled["properties"].as_array_mut().unwrap().reverse();
    let (status, again) = a.declare(shuffled).await;
    assert_eq!((status, &again["id"]), (StatusCode::OK, &first["id"]));
    let mut other = email_type();
    other["channel"] = json!("mail");
    assert_eq!(
        code(&a.declare(other).await),
        (StatusCode::CONFLICT, Some("type_exists"))
    );
    for (body, expected) in [
        (
            json!({"name":"email","channel":"email","direction":"outbound"}),
            "type_name_invalid",
        ),
        (
            json!({"name":"email.sent.a.b.c","channel":"email","direction":"outbound"}),
            "type_name_invalid",
        ),
        (
            json!({"name":"email.x","channel":"E-mail","direction":"outbound"}),
            "channel_invalid",
        ),
        (
            json!({"name":"link.clicked","channel":"link","direction":"inbound"}),
            "type_reserved",
        ),
        (
            json!({"name":"email.y","channel":"email","direction":"outbound","properties":(0..33).map(|i| json!({"name":format!("p{i}"),"type":"boolean"})).collect::<Vec<_>>()}),
            "properties_invalid",
        ),
        (
            json!({"name":"email.z","channel":"email","direction":"outbound","properties":[{"name":"n","type":"number","max_length":3}]}),
            "properties_invalid",
        ),
        (
            json!({"name":"email.w","channel":"email","direction":"outbound","stage":"Bad Stage"}),
            "stage_invalid",
        ),
    ] {
        assert_eq!(
            code(&a.declare(body).await),
            (StatusCode::BAD_REQUEST, Some(expected))
        );
    }
    assert_eq!(
        a.declare(json!({"name":"email.v","channel":"email","direction":"sideways"}))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    // Reads: a definitions key and any signed-in reader; an activities-only key cannot.
    let id = first["id"].as_str().unwrap();
    assert_eq!(
        a.w.key(&a.defs, "GET", "/v1/activity-types", None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        a.w.key(&a.writer, "GET", &format!("/v1/activity-types/{id}"), None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let store = a.w.store().as_str().unwrap().to_owned();
    a.w.c.f.upstream.mode.store(3, Ordering::Release);
    let (status, list) =
        a.w.user("GET", &format!("/v1/activity-types?store_id={store}"), None)
            .await;
    assert_eq!(
        (status, list["items"].as_array().unwrap().len()),
        (StatusCode::OK, 1)
    );
    assert_eq!(
        a.w.user("GET", &format!("/v1/activity-types/{id}"), None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        a.w.user(
            "POST",
            "/v1/activity-types",
            Some(
                json!({"store_id":store,"name":"call.done","channel":"call","direction":"outbound"})
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    a.w.c.f.upstream.mode.store(0, Ordering::Release);
    assert_eq!(
        code(&a.w.user("GET", "/v1/activity-types", None).await),
        (StatusCode::BAD_REQUEST, Some("store_required"))
    );
    // Another store's key sees nothing and changes nothing.
    let second = a.w.second_store().await;
    let other_defs = Crm::issue(&a.w.c, &second["id"], &["definitions:write"]).await;
    assert_eq!(
        a.w.key(
            &other_defs,
            "GET",
            &format!("/v1/activity-types/{id}"),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        a.w.key(
            &other_defs,
            "PATCH",
            &format!("/v1/activity-types/{id}"),
            Some(json!({"revision":1,"enabled":false}))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    // Listing pages by name.
    for name in ["call.completed", "chat.replied", "site.reviewed"] {
        a.declare(
            json!({"name":name,"channel":name.split('.').next().unwrap(),"direction":"inbound"}),
        )
        .await;
    }
    let (_, page) =
        a.w.key(&a.defs, "GET", "/v1/activity-types?limit=3", None)
            .await;
    let c = page["next_cursor"].as_str().unwrap();
    let (_, rest) =
        a.w.key(
            &a.defs,
            "GET",
            &format!("/v1/activity-types?limit=3&cursor={c}"),
            None,
        )
        .await;
    assert_eq!(rest["items"][0]["name"], "site.reviewed");
    assert!(rest["next_cursor"].is_null());
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM attribution_audit WHERE action LIKE 'activity_type.%'",
    )
    .fetch_all(a.w.pool())
    .await
    .unwrap();
    assert_eq!(
        actions.len(),
        4,
        "one audit row per created type, none for the retry"
    );
    a.w.c.f.close().await;
}

#[tokio::test]
async fn attribution_activity_types_contract_starter_set_is_accepted() {
    let a = Act::new().await;
    let starter: Vec<Value> = serde_json::from_str(include_str!(
        "../../../contract/examples/activity-types-starter.json"
    ))
    .unwrap();
    for definition in starter {
        let (status, body) = a.declare(definition).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    assert_eq!(a.w.count("attribution_activity_types").await, 5);
    a.w.c.f.close().await;
}

#[tokio::test]
async fn attribution_activity_types_competing_creations_end_with_one_type() {
    let a = Act::new().await;
    let results = join_all((0..8).map(|_| a.declare(email_type())).collect()).await;
    let ids: std::collections::BTreeSet<_> = results
        .iter()
        .map(|(s, b)| {
            assert!(s.is_success(), "{s} {b}");
            b["id"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(ids.len(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|(s, _)| *s == StatusCode::CREATED)
            .count(),
        1
    );
    assert_eq!(a.w.count("attribution_activity_types").await, 1);
    a.w.c.f.close().await;
}

#[tokio::test]
async fn attribution_activity_types_changes_refused_once_used_and_serialized() {
    let a = Act::new().await;
    let (_, t) = a.declare(email_type()).await;
    let path = format!("/v1/activity-types/{}", t["id"].as_str().unwrap());
    let patch = |body: Value| a.w.key(&a.defs, "PATCH", &path, Some(body));
    let without_score = json!([{"name":"subject","type":"string","required":true},{"name":"template","type":"string","max_length":40},{"name":"opened_link","type":"boolean"},{"name":"scheduled_for","type":"timestamp"}]);
    // Unused: removing a property is allowed.
    let (status, t2) = patch(json!({"revision":1,"properties":without_score})).await;
    assert_eq!((status, &t2["revision"]), (StatusCode::OK, &json!(2)));
    assert_eq!(
        code(&patch(json!({"revision":1,"enabled":false})).await),
        (StatusCode::CONFLICT, Some("stale_revision"))
    );
    let profile = a.w.person("ana@shop.com").await;
    assert_eq!(a.email(&profile, "k1").await.0, StatusCode::CREATED);
    // Used: removing or retyping a property is refused.
    let removed = json!([{"name":"subject","type":"string","required":true}]);
    assert_eq!(
        code(&patch(json!({"revision":2,"properties":removed})).await),
        (StatusCode::CONFLICT, Some("type_in_use"))
    );
    let mut retyped = without_score.clone();
    retyped[1]["type"] = json!("number");
    retyped[1].as_object_mut().unwrap().remove("max_length");
    assert_eq!(
        code(&patch(json!({"revision":2,"properties":retyped})).await),
        (StatusCode::CONFLICT, Some("type_in_use"))
    );
    // Compatible: add a property, relax a bound, rename the channel.
    let mut added = without_score.clone();
    added
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"campaign_step","type":"number"}));
    added[0]["required"] = json!(false);
    let (status, t3) =
        patch(json!({"revision":2,"properties":added,"channel":"mail","stage":"contacted"})).await;
    assert_eq!(status, StatusCode::OK, "{t3}");
    assert_eq!(
        (t3["revision"].as_i64(), t3["stage"].as_str()),
        (Some(3), Some("contacted"))
    );
    let (_, t4) = patch(json!({"revision":3,"stage":null,"enabled":false})).await;
    assert_eq!(
        (t4["stage"].is_null(), &t4["enabled"]),
        (true, &json!(false))
    );
    assert_eq!(
        code(&a.email(&profile, "k2").await),
        (StatusCode::CONFLICT, Some("type_disabled"))
    );
    // Competing: a property removal and a write using that property, on a fresh
    // unused type each round. Exactly one of them succeeds.
    for round in 0..6 {
        let name = format!("call.round{round}");
        let (_, t) = a.declare(json!({"name":name,"channel":"call","direction":"outbound","properties":[{"name":"minutes","type":"number"}]})).await;
        let p = format!("/v1/activity-types/{}", t["id"].as_str().unwrap());
        let remove = a.w.key(
            &a.defs,
            "PATCH",
            &p,
            Some(json!({"revision":1,"properties":[]})),
        );
        let write = a.record(json!({"activity_key":format!("r{round}"),"profile_id":profile["id"],"type":name,"occurred_at":ago(1),"properties":{"minutes":3}}));
        let ((ps, pb), (ws, wb)) = tokio::join!(remove, write);
        let removed = ps == StatusCode::OK;
        let written = ws == StatusCode::CREATED;
        assert!(removed ^ written, "{ps} {pb} / {ws} {wb}");
        if removed {
            assert_eq!(wb["code"], "property_undeclared");
        } else {
            assert_eq!(pb["code"], "type_in_use");
        }
    }
    a.w.c.f.close().await;
}

#[tokio::test]
async fn attribution_activities_refusals_and_recorded_facts() {
    let a = Act::new().await;
    a.declare(email_type()).await;
    let profile = a.w.person("ana@shop.com").await;
    let base = || json!({"activity_key":"k","profile_id":profile["id"],"type":"email.sent","occurred_at":ago(5),"properties":{"subject":"Hi"}});
    let with = |key: &str, value: Value| {
        let mut b = base();
        b[key] = value;
        b
    };
    let props = |p: Value| with("properties", p);
    let long = "x".repeat(2000);
    a.declare(json!({"name":"note.long","channel":"note","direction":"internal","properties":(0..5).map(|i| json!({"name":format!("s{i}"),"type":"string"})).collect::<Vec<_>>()})).await;
    let mut too_large = with("type", json!("note.long"));
    too_large["properties"] = json!({"s0":long,"s1":long,"s2":long,"s3":long,"s4":long});
    let second = a.w.second_store().await;
    let (_, foreign_campaign) = response(
        &a.w.c.f.app,
        write(
            &a.w.c.f,
            "POST",
            "/v1/campaigns",
            &json!({"store_id":second["id"],"name":"Other"}),
            Uuid::new_v4(),
            &Utc::now().to_rfc3339(),
        ),
    )
    .await;
    let other_ad = change(&a.w.c.f, "POST", "/v1/ads", json!({"store_id":a.w.store(),"campaign_id":a.w.c.campaign["id"],"name":"Second ad","advertised_product_id":null})).await;
    let other_campaign = change(
        &a.w.c.f,
        "POST",
        "/v1/campaigns",
        json!({"store_id":a.w.store(),"name":"Sibling"}),
    )
    .await;
    let foreign_profile = {
        let key_b = Crm::issue(&a.w.c, &second["id"], &["profiles:write"]).await;
        a.w.key(
            &key_b,
            "POST",
            "/v1/profiles/resolve",
            Some(json!({"identifiers":[{"kind":"email","value":"b@shop.com"}],"kind":"person"})),
        )
        .await
        .1
    };
    let defs_b = Crm::issue(&a.w.c, &second["id"], &["definitions:write"]).await;
    a.w.key(
        &defs_b,
        "POST",
        "/v1/activity-types",
        Some(json!({"name":"only.there","channel":"x","direction":"inbound"})),
    )
    .await;
    for (body, status, expected) in [
        (
            with("type", json!("nope.sent")),
            StatusCode::BAD_REQUEST,
            "type_unknown",
        ),
        (
            with("type", json!("only.there")),
            StatusCode::BAD_REQUEST,
            "type_unknown",
        ),
        (
            with("type", json!("link.clicked")),
            StatusCode::BAD_REQUEST,
            "type_reserved",
        ),
        (
            props(json!({"subject":"Hi","color":"red"})),
            StatusCode::BAD_REQUEST,
            "property_undeclared",
        ),
        (
            props(json!({"score":1})),
            StatusCode::BAD_REQUEST,
            "property_required",
        ),
        (
            props(json!({"subject":"Hi","score":"1"})),
            StatusCode::BAD_REQUEST,
            "property_invalid",
        ),
        (
            props(json!({"subject":"Hi","template":"t".repeat(41)})),
            StatusCode::BAD_REQUEST,
            "property_invalid",
        ),
        (too_large, StatusCode::BAD_REQUEST, "properties_too_large"),
        (
            with(
                "occurred_at",
                json!((Utc::now() + Days::minutes(5)).to_rfc3339()),
            ),
            StatusCode::BAD_REQUEST,
            "occurred_at_invalid",
        ),
        (
            with(
                "occurred_at",
                json!((Utc::now() - Days::days(366)).to_rfc3339()),
            ),
            StatusCode::BAD_REQUEST,
            "occurred_at_invalid",
        ),
        (
            with("occurred_at", json!("yesterday")),
            StatusCode::BAD_REQUEST,
            "occurred_at_invalid",
        ),
        (
            with("activity_key", json!("has space")),
            StatusCode::BAD_REQUEST,
            "activity_key_invalid",
        ),
        (
            with("profile_id", foreign_profile["id"].clone()),
            StatusCode::NOT_FOUND,
            "not_found",
        ),
        (
            with("campaign_id", foreign_campaign["id"].clone()),
            StatusCode::BAD_REQUEST,
            "campaign_invalid",
        ),
        (
            with("ad_id", a.w.c.ad["id"].clone()),
            StatusCode::BAD_REQUEST,
            "ad_invalid",
        ),
    ] {
        let result = a.record(body).await;
        assert_eq!(result.0, status, "{expected} {}", result.1);
        if status == StatusCode::BAD_REQUEST {
            assert_eq!(result.1["code"], expected);
        }
    }
    let mut mismatched = with("campaign_id", other_campaign["id"].clone());
    mismatched["ad_id"] = other_ad["id"].clone();
    assert_eq!(
        code(&a.record(mismatched).await),
        (StatusCode::BAD_REQUEST, Some("ad_invalid"))
    );
    assert_eq!(a.count().await, 0, "no refusal wrote anything");
    // Accepted: the type revision, channel, direction and campaign/ad names are frozen.
    let mut ok =
        props(json!({"subject":"Hi","scheduled_for":"2026-12-09T10:00:00+01:00","score":2}));
    ok["campaign_id"] = a.w.c.campaign["id"].clone();
    ok["ad_id"] = a.w.c.ad["id"].clone();
    let (status, stored) = a.record(ok).await;
    assert_eq!(status, StatusCode::CREATED, "{stored}");
    assert_eq!(
        (
            stored["type_revision"].as_i64(),
            stored["channel"].as_str(),
            stored["direction"].as_str()
        ),
        (Some(1), Some("email"), Some("outbound"))
    );
    assert_eq!(
        stored["properties"]["scheduled_for"],
        "2026-12-09T09:00:00.000000Z"
    );
    assert_eq!(
        (stored["campaign_name"].as_str(), stored["ad_name"].as_str()),
        (Some("Campaign before"), Some("Ad before"))
    );
    assert_eq!(
        (
            stored["actor_kind"].as_str(),
            &stored["suppressed_at_write"]
        ),
        (Some("merchant"), &json!(false))
    );
    change(
        &a.w.c.f,
        "PATCH",
        &format!("/v1/campaigns/{}", a.w.c.campaign["id"].as_str().unwrap()),
        json!({"name":"Campaign after"}),
    )
    .await;
    change(
        &a.w.c.f,
        "PATCH",
        &format!("/v1/ads/{}", a.w.c.ad["id"].as_str().unwrap()),
        json!({"name":"Ad after"}),
    )
    .await;
    let type_id = sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM attribution_activity_types WHERE name='email.sent'",
    )
    .fetch_one(a.w.pool())
    .await
    .unwrap();
    a.w.key(
        &a.defs,
        "PATCH",
        &format!("/v1/activity-types/{type_id}"),
        Some(json!({"revision":1,"channel":"mail"})),
    )
    .await;
    let (_, timeline) =
        a.w.key(
            &a.reader,
            "GET",
            &format!("{}/activities", profile_path(&profile["id"])),
            None,
        )
        .await;
    let item = &timeline["items"][0];
    assert_eq!(
        (
            item["campaign_name"].as_str(),
            item["ad_name"].as_str(),
            item["channel"].as_str()
        ),
        (Some("Campaign before"), Some("Ad before"), Some("email"))
    );
    // A signed-in manager records too; a reader and keys without the scope cannot.
    let (status, by_user) = a.w.user("POST", "/v1/activities", Some(json!({"store_id":a.w.store(),"activity_key":"u1","profile_id":profile["id"],"type":"email.sent","occurred_at":ago(1),"properties":{"subject":"Hi"}}))).await;
    assert_eq!(
        (status, by_user["actor_kind"].as_str()),
        (StatusCode::CREATED, Some("user"))
    );
    a.w.c.f.upstream.mode.store(3, Ordering::Release);
    assert_eq!(a.w.user("POST", "/v1/activities", Some(json!({"store_id":a.w.store(),"activity_key":"u2","profile_id":profile["id"],"type":"email.sent","occurred_at":ago(1),"properties":{"subject":"Hi"}}))).await.0, StatusCode::FORBIDDEN);
    a.w.c.f.upstream.mode.store(0, Ordering::Release);
    let links = Crm::issue(&a.w.c, a.w.store(), &["links:write"]).await;
    for key in [&a.reader, &a.defs, &links, &a.w.key] {
        assert_eq!(
            a.w.key(
                key,
                "POST",
                "/v1/activities",
                Some(with("activity_key", json!("denied")))
            )
            .await
            .0,
            StatusCode::FORBIDDEN
        );
    }
    let mut named = with("activity_key", json!("named"));
    named["store_id"] = second["id"].clone();
    assert_eq!(
        a.record(named).await.0,
        StatusCode::NOT_FOUND,
        "a key cannot name another store"
    );
    assert_eq!(a.count().await, 2);
    a.w.c.f.close().await;
}

#[tokio::test]
async fn attribution_activities_suppression_flag_is_recorded_not_refused() {
    let a = Act::new().await;
    a.declare(email_type()).await;
    a.declare(json!({"name":"email.replied","channel":"email","direction":"inbound"}))
        .await;
    let profile = a.w.person("gone@shop.com").await;
    a.w.key(
        &a.w.key,
        "POST",
        "/v1/suppressions",
        Some(json!({"kind":"email","value":"gone@shop.com","reason":"asked"})),
    )
    .await;
    let (status, sent) = a.email(&profile, "s1").await;
    assert_eq!(
        (status, &sent["suppressed_at_write"]),
        (StatusCode::CREATED, &json!(true))
    );
    let (status, reply) = a.record(json!({"activity_key":"s2","profile_id":profile["id"],"type":"email.replied","occurred_at":ago(1)})).await;
    assert_eq!(
        (status, &reply["suppressed_at_write"]),
        (StatusCode::CREATED, &json!(false))
    );
    let (_, violations) =
        a.w.key(
            &a.reader,
            "GET",
            "/v1/activities?suppressed_at_write=true",
            None,
        )
        .await;
    assert_eq!(violations["items"].as_array().unwrap().len(), 1);
    assert_eq!(violations["items"][0]["id"], sent["id"]);
    a.w.c.f.close().await;
}

#[tokio::test]
async fn attribution_activities_idempotency_competing_identical_and_conflicting_deliveries() {
    let a = Act::new().await;
    let (_, t) = a.declare(email_type()).await;
    let profile = a.w.person("ana@shop.com").await;
    let body = json!({"activity_key":"once","profile_id":profile["id"],"type":"email.sent","occurred_at":ago(5),"properties":{"subject":"Hi"}});
    let results = join_all((0..8).map(|_| a.record(body.clone())).collect()).await;
    let ids: std::collections::BTreeSet<_> = results
        .iter()
        .map(|(s, b)| {
            assert!(s.is_success(), "{s} {b}");
            b["id"].as_str().unwrap().to_owned()
        })
        .collect();
    assert_eq!(
        (
            ids.len(),
            results
                .iter()
                .filter(|(s, _)| *s == StatusCode::CREATED)
                .count()
        ),
        (1, 1)
    );
    // Conflicting deliveries of one key: one row; every other is the stored one or 409.
    let conflicting = join_all((0..8).map(|i| a.record(json!({"activity_key":"twice","profile_id":profile["id"],"type":"email.sent","occurred_at":ago(5),"properties":{"subject":format!("v{i}")}}))).collect()).await;
    let created = conflicting
        .iter()
        .filter(|(s, _)| *s == StatusCode::CREATED)
        .count();
    let refused = conflicting
        .iter()
        .filter(|(s, b)| *s == StatusCode::CONFLICT && b["code"] == "activity_key_conflict")
        .count();
    assert_eq!((created, refused), (1, 7));
    assert_eq!(a.count().await, 2);
    // An exact retry succeeds after a compatible type change and after disabling.
    let path = format!("/v1/activity-types/{}", t["id"].as_str().unwrap());
    let mut props = email_type()["properties"].clone();
    props
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"locale","type":"string","required":true}));
    assert_eq!(
        a.w.key(
            &a.defs,
            "PATCH",
            &path,
            Some(json!({"revision":1,"properties":props}))
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, replay) = a.record(body.clone()).await;
    assert_eq!(
        (status, replay["id"].as_str()),
        (StatusCode::OK, ids.iter().next().map(String::as_str))
    );
    assert_eq!(
        a.w.key(
            &a.defs,
            "PATCH",
            &path,
            Some(json!({"revision":2,"enabled":false}))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(a.record(body.clone()).await.0, StatusCode::OK);
    // The same instant written in another offset is the same request; another value is not.
    let mut shifted = body.clone();
    let at = chrono::DateTime::parse_from_rfc3339(body["occurred_at"].as_str().unwrap()).unwrap();
    shifted["occurred_at"] = json!(
        at.with_timezone(&chrono::FixedOffset::east_opt(3600).unwrap())
            .to_rfc3339()
    );
    assert_eq!(a.record(shifted).await.0, StatusCode::OK);
    let mut changed = body.clone();
    changed["properties"]["subject"] = json!("Other");
    assert_eq!(
        code(&a.record(changed).await),
        (StatusCode::CONFLICT, Some("activity_key_conflict"))
    );
    assert_eq!(a.count().await, 2);
    a.w.c.f.close().await;
}

#[tokio::test]
async fn attribution_activities_idempotency_failed_transaction_then_retry_stores_one() {
    let a = Act::new().await;
    a.declare(email_type()).await;
    let profile = a.w.person("ana@shop.com").await;
    let body = json!({"activity_key":"after-failure","profile_id":profile["id"],"type":"email.sent","occurred_at":ago(5),"properties":{"subject":"Hi"}});
    let activity = serde_json::from_value::<ActivityWrite>(body.clone())
        .unwrap()
        .parse()
        .unwrap();
    let company = a.w.c.f.upstream.company;
    let mut tx = a.w.pool().begin().await.unwrap();
    // The production lock statement, then the production write, then a failure
    // before commit (stand-in: a rollback, not a fault inside a real request).
    sqlx::query("SELECT version FROM attribution_tenants WHERE company_id=$1 FOR UPDATE")
        .bind(company.0)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let actor = crate::adapters::management::Actor {
        company,
        kind: crate::adapters::management::ActorKind::Merchant,
        id: Uuid::new_v4(),
    };
    let (created, _) = acts::record_core(
        &mut tx,
        company,
        a.w.store_id(),
        actor,
        &activity,
        365,
        true,
    )
    .await
    .unwrap();
    assert!(created);
    tx.rollback().await.unwrap();
    assert_eq!(
        a.count().await,
        0,
        "nothing survives the failed transaction"
    );
    assert_eq!(a.record(body.clone()).await.0, StatusCode::CREATED);
    assert_eq!(a.record(body).await.0, StatusCode::OK);
    assert_eq!(a.count().await, 1);
    a.w.c.f.close().await;
}

#[tokio::test]
async fn attribution_activities_idempotency_lost_commit_acknowledgement_retry_returns_stored() {
    let mut a = Act::new().await;
    a.declare(email_type()).await;
    let profile = a.w.person("ana@shop.com").await;
    let body = json!({"activity_key":"lost-ack","profile_id":profile["id"],"type":"email.sent","occurred_at":ago(5),"properties":{"subject":"Hi"}});
    let proxy = super::wire_proxy::Proxy::new(&a.w.c.f._database.options).await;
    a.w.c.f.setup.store.pool = proxy.pool.clone();
    rebuild(&mut a.w.c.f);
    proxy.mode.store(1, Ordering::Release);
    let app = a.w.c.f.app.clone();
    let request = Request::builder()
        .method("POST")
        .uri("/v1/activities")
        .header("authorization", format!("Bearer {}", a.writer))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let pending = tokio::spawn(async move { send(&app, request).await });
    proxy.observed().await;
    let (status, _) = tokio::time::timeout(Duration::from_secs(5), pending)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        a.count().await,
        1,
        "the real COMMIT succeeded before its acknowledgement was lost"
    );
    let stored: Uuid = sqlx::query_scalar("SELECT id FROM attribution_activities")
        .fetch_one(a.w.pool())
        .await
        .unwrap();
    let (status, replay) = a.record(body).await;
    assert_eq!(
        (status, replay["id"].as_str()),
        (StatusCode::OK, Some(stored.to_string().as_str()))
    );
    assert_eq!(a.count().await, 1);
    proxy.close().await;
    a.w.c.f.close().await;
}

#[tokio::test]
async fn attribution_activities_read_ordering_cursors_filters_and_scope() {
    let a = Act::new().await;
    a.declare(email_type()).await;
    a.declare(json!({"name":"call.completed","channel":"call","direction":"outbound"}))
        .await;
    let ana = a.w.person("ana@shop.com").await;
    let bob = a.w.person("bob@shop.com").await;
    let same = ago(30);
    let mut ids = Vec::new();
    for i in 0..5 {
        let (_, b) = a.record(json!({"activity_key":format!("e{i}"),"profile_id":ana["id"],"type":"email.sent","occurred_at":same,"properties":{"subject":"Hi"}})).await;
        ids.push(b["id"].as_str().unwrap().to_owned());
    }
    a.record(json!({"activity_key":"c1","profile_id":ana["id"],"type":"call.completed","occurred_at":ago(60),"campaign_id":a.w.c.campaign["id"]})).await;
    a.record(json!({"activity_key":"b1","profile_id":bob["id"],"type":"email.sent","occurred_at":ago(10),"properties":{"subject":"Hi"}})).await;
    let path = format!("{}/activities", profile_path(&ana["id"]));
    // Equal timestamps order by id, newest page first; new arrivals never shift a page.
    let (status, first) =
        a.w.key(&a.reader, "GET", &format!("{path}?limit=2"), None)
            .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let mut seen: Vec<String> = first["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect();
    let mut cursor = first["next_cursor"].as_str().map(str::to_owned);
    a.record(json!({"activity_key":"late","profile_id":ana["id"],"type":"email.sent","occurred_at":ago(0),"properties":{"subject":"Hi"}})).await;
    while let Some(c) = cursor {
        let (_, page) =
            a.w.key(
                &a.reader,
                "GET",
                &format!("{path}?limit=2&cursor={c}"),
                None,
            )
            .await;
        seen.extend(
            page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["id"].as_str().unwrap().to_owned()),
        );
        cursor = page["next_cursor"].as_str().map(str::to_owned);
    }
    let mut expected = ids.clone();
    expected.sort();
    expected.reverse();
    assert_eq!(
        seen.len(),
        6,
        "five equal-time emails then the call, no duplicate or skip"
    );
    assert_eq!(seen[..5], expected[..]);
    // Filters and their combinations.
    let count = |q: String| {
        let a = &a;
        async move {
            let (status, body) = a.w.key(&a.reader, "GET", &q, None).await;
            assert_eq!(status, StatusCode::OK, "{q} {body}");
            body["items"].as_array().unwrap().len()
        }
    };
    assert_eq!(count(format!("{path}?type=call.completed")).await, 1);
    assert_eq!(count(format!("{path}?channel=email")).await, 6);
    assert_eq!(
        count(format!(
            "{path}?campaign_id={}",
            a.w.c.campaign["id"].as_str().unwrap()
        ))
        .await,
        1
    );
    let from = urlencoding(&ago(45));
    assert_eq!(
        count(format!("{path}?from={from}&type=email.sent")).await,
        6
    );
    assert_eq!(count(format!("{path}?to={from}")).await, 1);
    assert_eq!(count("/v1/activities?type=email.sent".into()).await, 7);
    assert_eq!(
        count("/v1/activities?channel=call&type=email.sent".into()).await,
        0
    );
    for bad in [
        format!("{path}?type=Bad"),
        format!("{path}?from=yesterday"),
        format!("{path}?limit=101"),
        format!("{path}?store_id={}", a.w.store().as_str().unwrap()),
    ] {
        assert_eq!(
            a.w.key(&a.reader, "GET", &bad, None).await.0,
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
    let (_, page) =
        a.w.key(&a.reader, "GET", &format!("{path}?limit=1"), None)
            .await;
    let c = page["next_cursor"].as_str().unwrap();
    assert_eq!(
        code(
            &a.w.key(
                &a.reader,
                "GET",
                &format!("{path}?limit=1&type=email.sent&cursor={c}"),
                None
            )
            .await
        ),
        (StatusCode::BAD_REQUEST, Some("cursor_invalid"))
    );
    // Foreign profiles, scope, and the user's store requirement.
    let second = a.w.second_store().await;
    let reader_b = Crm::issue(&a.w.c, &second["id"], &["profiles:read"]).await;
    assert_eq!(
        a.w.key(&reader_b, "GET", &path, None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        a.w.key(
            &a.reader,
            "GET",
            &format!("/v1/profiles/{}/activities", Uuid::new_v4()),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        a.w.key(&a.writer, "GET", &path, None).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        code(&a.w.user("GET", "/v1/activities", None).await),
        (StatusCode::BAD_REQUEST, Some("store_required"))
    );
    let (status, all) =
        a.w.user(
            "GET",
            &format!("/v1/activities?store_id={}", a.w.store().as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(
        (status, all["items"].as_array().unwrap().len()),
        (StatusCode::OK, 8)
    );
    assert_eq!(a.w.user("GET", &path, None).await.0, StatusCode::OK);
    a.w.c.f.close().await;
}

fn urlencoding(value: &str) -> String {
    value.replace('+', "%2B").replace(':', "%3A")
}

#[tokio::test]
async fn attribution_activities_lifecycle_deleted_company_refused_and_purged() {
    let a = Act::new().await;
    a.declare(email_type()).await;
    let profile = a.w.person("ana@shop.com").await;
    a.email(&profile, "k").await;
    a.w.c.f.upstream.mode.store(5, Ordering::Release);
    a.w.c
        .f
        .service
        .refresh(a.w.c.f.upstream.company, None)
        .await
        .unwrap();
    assert!(!a.email(&profile, "k2").await.0.is_success());
    assert!(
        !a.declare(json!({"name":"call.done","channel":"call","direction":"outbound"}))
            .await
            .0
            .is_success()
    );
    assert!(
        !a.w.key(&a.reader, "GET", "/v1/activities", None)
            .await
            .0
            .is_success()
    );
    let policy = a.w.c.f._database.config().retention;
    let mut calls = 0;
    while !crate::adapters::retention::batch(a.w.pool(), a.w.c.f.upstream.company.0, policy)
        .await
        .unwrap()
        .purged
    {
        calls += 1;
        assert!(calls < 40);
    }
    for table in ["attribution_activities", "attribution_activity_types"] {
        assert_eq!(a.w.count(table).await, 0, "{table}");
    }
    a.w.c.f.close().await;
}
