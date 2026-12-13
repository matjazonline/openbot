//! Segments over the production router, real sessions, keys and PostgreSQL
//! (plan 05A). Membership is checked against a fixed dataset by hand.
use super::crm_tests::{Crm, join_all};
use super::*;
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use sqlx::Row;
use std::collections::BTreeSet;

/// Inserts fixture rows directly, so evaluation is tested on exactly known data.
pub(crate) struct Seed {
    pub(crate) pool: sqlx::PgPool,
    pub(crate) company: Uuid,
    pub(crate) store: Uuid,
}
impl Seed {
    pub(crate) fn of(w: &Crm) -> Self {
        Self {
            pool: w.pool().clone(),
            company: w.c.f.upstream.company.0,
            store: w.store_id().0,
        }
    }
    pub(crate) fn with_store(&self, store: Uuid) -> Self {
        Self {
            pool: self.pool.clone(),
            company: self.company,
            store,
        }
    }
    /// A second company with one store, created directly.
    pub(crate) async fn foreign(&self) -> Self {
        let company = Uuid::new_v4();
        let store = Uuid::new_v4();
        sqlx::query("INSERT INTO attribution_tenants(company_id,version,state,changed_at) VALUES($1,1,'active',clock_timestamp())")
            .bind(company).execute(&self.pool).await.unwrap();
        sqlx::query("INSERT INTO attribution_stores(id,company_id,name,timezone) VALUES($1,$2,'Foreign','UTC')")
            .bind(store).bind(company).execute(&self.pool).await.unwrap();
        Self {
            pool: self.pool.clone(),
            company,
            store,
        }
    }
    pub(crate) async fn profile(&self, kind: &str, attributes: Value) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO attribution_profiles(id,company_id,store_id,kind,display_name,attributes) VALUES($1,$2,$3,$4,'Fixture',$5)")
            .bind(id).bind(self.company).bind(self.store).bind(kind).bind(attributes)
            .execute(&self.pool).await.unwrap();
        id
    }
    pub(crate) async fn tag(&self, profile: Uuid, tag: &str) {
        sqlx::query("INSERT INTO attribution_profile_tags(company_id,store_id,profile_id,tag) VALUES($1,$2,$3,$4)")
            .bind(self.company).bind(self.store).bind(profile).bind(tag)
            .execute(&self.pool).await.unwrap();
    }
    pub(crate) async fn email(&self, profile: Uuid, value: &str) {
        sqlx::query("INSERT INTO attribution_profile_identifiers(company_id,store_id,profile_id,kind,value) VALUES($1,$2,$3,'email',$4)")
            .bind(self.company).bind(self.store).bind(profile).bind(value)
            .execute(&self.pool).await.unwrap();
    }
    pub(crate) async fn suppress(&self, kind: &str, value: &str) {
        sqlx::query("INSERT INTO attribution_suppressions(id,company_id,store_id,kind,value,reason,actor_kind,actor_id) VALUES($1,$2,$3,$4,$5,'asked','user',$6)")
            .bind(Uuid::new_v4()).bind(self.company).bind(self.store).bind(kind).bind(value).bind(Uuid::new_v4())
            .execute(&self.pool).await.unwrap();
    }
    pub(crate) async fn activity_type(&self, name: &str, channel: &str, direction: &str) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO attribution_activity_types(id,company_id,store_id,name,channel,direction) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(id).bind(self.company).bind(self.store).bind(name).bind(channel).bind(direction)
            .execute(&self.pool).await.unwrap();
        id
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn activity(
        &self,
        profile: Uuid,
        type_name: &str,
        at: DateTime<Utc>,
        campaign: Option<Uuid>,
        ad: Option<Uuid>,
        properties: Value,
        suppressed: bool,
    ) {
        let row = sqlx::query("SELECT id,channel,direction FROM attribution_activity_types WHERE company_id=$1 AND store_id=$2 AND name=$3")
            .bind(self.company).bind(self.store).bind(type_name)
            .fetch_one(&self.pool).await.unwrap();
        let type_id: Uuid = row.get("id");
        let channel: String = row.get("channel");
        let direction: String = row.get("direction");
        sqlx::query("INSERT INTO attribution_activities(id,company_id,store_id,profile_id,type_id,type_name,type_revision,channel,direction,occurred_at,campaign_id,campaign_name,ad_id,ad_name,properties,actor_kind,actor_id,activity_key,fingerprint,suppressed_at_write) \
            VALUES($1,$2,$3,$4,$5,$6,1,$7,$8,$9,$10,CASE WHEN $10::uuid IS NULL THEN NULL ELSE 'Campaign' END,$11,CASE WHEN $11::uuid IS NULL THEN NULL ELSE 'Ad' END,$12,'merchant',$13,$14,$15,$16)")
            .bind(Uuid::new_v4()).bind(self.company).bind(self.store).bind(profile).bind(type_id).bind(type_name)
            .bind(channel).bind(direction).bind(at).bind(campaign).bind(ad).bind(properties)
            .bind(Uuid::new_v4()).bind(format!("fixture:{}", Uuid::new_v4())).bind(vec![0u8; 32]).bind(suppressed)
            .execute(&self.pool).await.unwrap();
    }
    pub(crate) async fn campaign(&self, stages: &[&str], finals: &[&str]) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO attribution_campaigns(id,company_id,store_id,name,stages,final_stages) VALUES($1,$2,$3,'Campaign',$4,$5)")
            .bind(id).bind(self.company).bind(self.store).bind(stages).bind(finals)
            .execute(&self.pool).await.unwrap();
        id
    }
    pub(crate) async fn ad(&self, campaign: Uuid) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO attribution_ads(id,company_id,store_id,campaign_id,name) VALUES($1,$2,$3,$4,'Ad')")
            .bind(id).bind(self.company).bind(self.store).bind(campaign)
            .execute(&self.pool).await.unwrap();
        id
    }
    /// An enrollment without a stage, with its creation history row.
    pub(crate) async fn enroll(
        &self,
        campaign: Uuid,
        profile: Uuid,
        ad: Option<Uuid>,
        at: DateTime<Utc>,
    ) -> Uuid {
        let id = Uuid::new_v4();
        let actor = Uuid::new_v4();
        sqlx::query("INSERT INTO attribution_enrollments(id,company_id,store_id,campaign_id,profile_id,ad_id,entered_at,stage_changed_at,actor_kind,actor_id) VALUES($1,$2,$3,$4,$5,$6,$7,$7,'merchant',$8)")
            .bind(id).bind(self.company).bind(self.store).bind(campaign).bind(profile).bind(ad).bind(at).bind(actor)
            .execute(&self.pool).await.unwrap();
        sqlx::query("INSERT INTO attribution_enrollment_stage_changes(company_id,store_id,enrollment_id,campaign_id,profile_id,from_stage,to_stage,changed_at,cause,actor_kind,actor_id) VALUES($1,$2,$3,$4,$5,NULL,NULL,$6,'enrollment','merchant',$7)")
            .bind(self.company).bind(self.store).bind(id).bind(campaign).bind(profile).bind(at).bind(actor)
            .execute(&self.pool).await.unwrap();
        id
    }
    /// Moves an enrollment, writing history and the entered-stages row (FTC-N002).
    pub(crate) async fn move_to(&self, enrollment: Uuid, to: &str, at: DateTime<Utc>) {
        let cause = if to == "stopped" {
            "suppression"
        } else {
            "manual"
        };
        let actor = (cause == "manual").then(Uuid::new_v4);
        sqlx::query("WITH old AS (SELECT campaign_id,profile_id,stage,entered_at FROM attribution_enrollments WHERE company_id=$1 AND id=$2), \
            up AS (UPDATE attribution_enrollments SET stage=$3,stage_changed_at=$4,revision=revision+1 WHERE company_id=$1 AND id=$2), \
            ent AS (INSERT INTO attribution_enrollment_stages_entered(company_id,store_id,campaign_id,enrollment_id,stage,entered_at) SELECT $1,$7,campaign_id,$2,$3,entered_at FROM old ON CONFLICT DO NOTHING) \
            INSERT INTO attribution_enrollment_stage_changes(company_id,store_id,enrollment_id,campaign_id,profile_id,from_stage,to_stage,changed_at,cause,actor_kind,actor_id) \
            SELECT $1,$7,$2,campaign_id,profile_id,stage,$3,$4,$5,CASE WHEN $6::uuid IS NULL THEN NULL ELSE 'user' END,$6 FROM old")
            .bind(self.company).bind(enrollment).bind(to).bind(at).bind(cause).bind(actor).bind(self.store)
            .execute(&self.pool).await.unwrap();
    }
    pub(crate) async fn segment(&self, name: &str, rule: Value) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO attribution_segments(id,company_id,store_id,name,rule) VALUES($1,$2,$3,$4,$5)")
            .bind(id).bind(self.company).bind(self.store).bind(name).bind(rule)
            .execute(&self.pool).await.unwrap();
        id
    }
}

/// The contract's schema `name`, from the checked-in OpenAPI document.
pub(crate) fn schema(name: &str) -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/contract/attribution.openapi.json"
    );
    let document: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    document["components"]["schemas"][name].clone()
}

/// A real response object has exactly the contract's properties: every required
/// one, and no other when the schema forbids additional properties.
pub(crate) fn conforms(schema: &Value, value: &Value) {
    let keys: BTreeSet<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let properties: BTreeSet<&str> = schema["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let required: BTreeSet<&str> = schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(
        required.is_subset(&keys),
        "missing {:?} in {value}",
        required.difference(&keys).collect::<Vec<_>>()
    );
    if schema["additionalProperties"] == json!(false) {
        assert!(
            keys.is_subset(&properties),
            "undeclared {:?} in {value}",
            keys.difference(&properties).collect::<Vec<_>>()
        );
    }
}

pub(crate) fn code(r: &(StatusCode, Value)) -> (StatusCode, Option<&str>) {
    (r.0, r.1["code"].as_str())
}

struct Fixture {
    w: Crm,
    seed: Seed,
    defs: String,
    reader: String,
    p: [Uuid; 5],
    campaign: Uuid,
    ad_a: Uuid,
    ad_b: Uuid,
    foreign_campaign: Uuid,
    foreign_ad: Uuid,
    foreign_store: Uuid,
}

const HOSTILE: &str = "' OR 1=1; DROP TABLE attribution_profiles; --";
const COMMENT: &str = "/* c */ $1 ?";

impl Fixture {
    async fn new() -> Self {
        let w = Crm::new().await;
        let seed = Seed::of(&w);
        let store = w.store().clone();
        let defs = Crm::issue(&w.c, &store, &["definitions:write"]).await;
        let reader = Crm::issue(&w.c, &store, &["profiles:read"]).await;
        for (name, channel, direction) in [
            ("email.sent", "email", "outbound"),
            ("email.replied", "email", "inbound"),
            ("link.clicked", "email", "inbound"),
        ] {
            seed.activity_type(name, channel, direction).await;
        }
        let campaign = seed.campaign(&["new", "talk", "won"], &["won"]).await;
        let ad_a = seed.ad(campaign).await;
        let ad_b = seed.ad(campaign).await;
        let long = "y".repeat(2000);
        let p1 = seed.profile("person", json!({"plan":"pro","score":5,"vip":true,"letters":["a","b"],"bio":"head chef at Ana's"})).await;
        let p2 = seed
            .profile(
                "person",
                json!({"plan":"free","score":"5","city":"Ljubljana","long":long}),
            )
            .await;
        let p3 = seed
            .profile("organization", json!({"score":1.0,"plan":["pro"]}))
            .await;
        let p4 = seed.profile("person", json!({})).await;
        let p5 = seed
            .profile(
                "person",
                json!({"plan":"pro","score":10,"note":HOSTILE,"remark":COMMENT}),
            )
            .await;
        seed.tag(p1, "vip").await;
        seed.tag(p2, "lead").await;
        seed.tag(p4, "vip").await;
        seed.tag(p4, "lead").await;
        seed.email(p1, "p1@a.example").await;
        seed.email(p4, "p4@b.example").await;
        seed.suppress("email", "p4@b.example").await;
        let now = Utc::now();
        let day = Duration::days(1);
        for at in [now - day, now - day * 2, now - day * 40] {
            seed.activity(p1, "email.sent", at, Some(campaign), None, json!({}), false)
                .await;
        }
        seed.activity(
            p1,
            "email.replied",
            now - day,
            Some(campaign),
            None,
            json!({}),
            false,
        )
        .await;
        seed.activity(p2, "email.sent", now - day, None, None, json!({}), false)
            .await;
        for _ in 0..2 {
            seed.activity(
                p2,
                "link.clicked",
                now - day,
                None,
                None,
                json!({"scanner_suspected":true,"scanner_rule":1}),
                false,
            )
            .await;
        }
        seed.activity(
            p3,
            "link.clicked",
            now - day,
            None,
            None,
            json!({"scanner_suspected":false,"scanner_rule":1}),
            false,
        )
        .await;
        for _ in 0..2 {
            seed.activity(
                p4,
                "email.sent",
                now - day,
                Some(campaign),
                None,
                json!({}),
                false,
            )
            .await;
        }
        let e1 = seed.enroll(campaign, p1, Some(ad_a), now - day * 3).await;
        seed.move_to(e1, "talk", now - day * 2).await;
        let e2 = seed.enroll(campaign, p2, Some(ad_b), now - day * 3).await;
        seed.move_to(e2, "new", now - day * 2).await;
        let e4 = seed.enroll(campaign, p4, None, now - day * 3).await;
        seed.move_to(e4, "stopped", now - day * 2).await;
        // A second store of this company with look-alike data, and its own definitions.
        let foreign_store_value = w.second_store().await;
        let foreign_store = Uuid::parse_str(foreign_store_value["id"].as_str().unwrap()).unwrap();
        let other = seed.with_store(foreign_store);
        other.activity_type("chat.opened", "chat", "inbound").await;
        let foreign_campaign = other.campaign(&["new", "lost"], &["lost"]).await;
        let foreign_ad = other.ad(foreign_campaign).await;
        let q1 = other
            .profile("person", json!({"plan":"pro","score":5}))
            .await;
        other.tag(q1, "vip").await;
        other.tag(q1, "elsewhere").await;
        // A foreign company with look-alike data.
        let alien = seed.foreign().await;
        let r1 = alien
            .profile("person", json!({"plan":"pro","score":5}))
            .await;
        alien.tag(r1, "vip").await;
        Self {
            w,
            seed,
            defs,
            reader,
            p: [p1, p2, p3, p4, p5],
            campaign,
            ad_a,
            ad_b,
            foreign_campaign,
            foreign_ad,
            foreign_store,
        }
    }
    async fn create(&self, name: &str, rule: Value) -> (StatusCode, Value) {
        self.w
            .key(
                &self.defs,
                "POST",
                "/v1/segments",
                Some(json!({"name": name, "rule": rule})),
            )
            .await
    }
    /// Members by profile index (1-based), through `/count` and every page of `/profiles`.
    async fn members(&self, rule: Value) -> BTreeSet<usize> {
        let name = format!("s-{}", Uuid::new_v4());
        let created = self.create(&name, rule.clone()).await;
        assert_eq!(created.0, StatusCode::CREATED, "{rule}: {}", created.1);
        let id = created.1["id"].as_str().unwrap().to_owned();
        let count = self
            .w
            .key(
                &self.reader,
                "GET",
                &format!("/v1/segments/{id}/count"),
                None,
            )
            .await;
        assert_eq!(count.0, StatusCode::OK, "{}", count.1);
        let mut found = BTreeSet::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut path = format!("/v1/segments/{id}/profiles?limit=2");
            if let Some(c) = &cursor {
                path.push_str(&format!("&cursor={c}"));
            }
            let page = self.w.key(&self.reader, "GET", &path, None).await;
            assert_eq!(page.0, StatusCode::OK, "{}", page.1);
            for item in page.1["items"].as_array().unwrap() {
                let pid = Uuid::parse_str(item["id"].as_str().unwrap()).unwrap();
                let index = self
                    .p
                    .iter()
                    .position(|p| *p == pid)
                    .expect("only this store's profiles")
                    + 1;
                assert!(found.insert(index), "no profile twice");
            }
            match page.1["next_cursor"].as_str() {
                Some(c) => cursor = Some(c.to_owned()),
                None => break,
            }
        }
        assert_eq!(
            count.1["count"].as_i64().unwrap() as usize,
            found.len(),
            "{rule}: count equals the list"
        );
        found
    }
}

fn set(v: &[usize]) -> BTreeSet<usize> {
    v.iter().copied().collect()
}

#[tokio::test]
async fn attribution_segments_each_leaf_and_node_matches_by_hand() {
    let f = Fixture::new().await;
    let c = f.campaign;
    let attr = |key: &str, op: &str, value: Value| json!({"attribute": {"key": key, "op": op, "value": value}});
    let cases: Vec<(Value, Vec<usize>)> = vec![
        // Typed attribute comparisons (gate G2 table).
        (attr("plan", "eq", json!("pro")), vec![1, 5]),
        (attr("plan", "neq", json!("pro")), vec![2]),
        (
            json!({"not": attr("plan", "eq", json!("pro"))}),
            vec![2, 3, 4],
        ),
        (attr("score", "gt", json!(4)), vec![1, 5]),
        (attr("score", "gte", json!(5)), vec![1, 5]),
        (attr("score", "lt", json!(5)), vec![3]),
        (attr("score", "lte", json!(1)), vec![3]),
        (attr("score", "eq", json!(1)), vec![3]),
        (attr("score", "eq", json!("5")), vec![2]),
        (attr("score", "eq", json!(5)), vec![1]),
        (attr("score", "neq", json!(5)), vec![3, 5]),
        (attr("score", "in", json!([5, "x"])), vec![1]),
        (attr("score", "in", json!(["5", 10])), vec![2, 5]),
        (attr("plan", "in", json!(["pro", "zzz"])), vec![1, 5]),
        (attr("plan", "contains", json!("pr")), vec![1, 5]),
        (attr("plan", "contains", json!("pro")), vec![1, 3, 5]),
        (attr("letters", "contains", json!("a")), vec![1]),
        (attr("letters", "eq", json!("a")), vec![]),
        (attr("letters", "in", json!(["a", "b"])), vec![]),
        (attr("letters", "neq", json!("a")), vec![]),
        (attr("letters", "gt", json!(0)), vec![]),
        (attr("vip", "eq", json!(true)), vec![1]),
        (attr("vip", "neq", json!(false)), vec![1]),
        (attr("vip", "contains", json!("t")), vec![]),
        (attr("bio", "contains", json!("chef")), vec![1]),
        (attr("bio", "contains", json!("%")), vec![]),
        (
            json!({"attribute": {"key": "vip", "op": "exists"}}),
            vec![1],
        ),
        (
            json!({"attribute": {"key": "plan", "op": "exists"}}),
            vec![1, 2, 3, 5],
        ),
        (
            json!({"not": {"attribute": {"key": "plan", "op": "exists"}}}),
            vec![4],
        ),
        // Hostile values are data.
        (attr("note", "eq", json!(HOSTILE)), vec![5]),
        (attr("note", "contains", json!("'; DROP")), vec![]),
        (attr("note", "contains", json!("1=1; DROP TABLE")), vec![5]),
        (attr("remark", "eq", json!(COMMENT)), vec![5]),
        (attr("remark", "contains", json!("/* c */ $1")), vec![5]),
        (attr("long", "eq", json!("y".repeat(2000))), vec![2]),
        (attr("long", "eq", json!("y".repeat(1999))), vec![]),
        // Tags, kind and contact status.
        (json!({"tag": "vip"}), vec![1, 4]),
        (json!({"tag": "lead"}), vec![2, 4]),
        (json!({"tag": "elsewhere"}), vec![]),
        (json!({"tag": "x--y"}), vec![]),
        (json!({"kind": "organization"}), vec![3]),
        (json!({"kind": "person"}), vec![1, 2, 4, 5]),
        (json!({"contact_status": "suppressed"}), vec![4]),
        (json!({"contact_status": "allowed"}), vec![1, 2, 3, 5]),
        // Activities: counts, the window, the campaign and suspected clicks.
        (
            json!({"activity": {"type": "email.sent", "min_count": 2}}),
            vec![1, 4],
        ),
        (
            json!({"activity": {"type": "email.sent", "min_count": 3}}),
            vec![1],
        ),
        (
            json!({"activity": {"type": "email.sent", "min_count": 3, "within_days": 30}}),
            vec![],
        ),
        (
            json!({"activity": {"type": "email.sent", "min_count": 2, "within_days": 30}}),
            vec![1, 4],
        ),
        (
            json!({"activity": {"type": "email.sent", "min_count": 3, "within_days": 41}}),
            vec![1],
        ),
        (
            json!({"activity": {"type": "email.sent", "min_count": 3, "within_days": 39}}),
            vec![],
        ),
        (
            json!({"activity": {"type": "email.sent", "min_count": 1, "campaign_id": c}}),
            vec![1, 4],
        ),
        (
            json!({"activity": {"type": "email.sent", "min_count": 1}}),
            vec![1, 2, 4],
        ),
        (
            json!({"activity": {"type": "link.clicked", "min_count": 1}}),
            vec![3],
        ),
        // Enrollments.
        (json!({"enrollment": {"campaign_id": c}}), vec![1, 2, 4]),
        (
            json!({"enrollment": {"campaign_id": c, "stage": "talk"}}),
            vec![1],
        ),
        (
            json!({"enrollment": {"campaign_id": c, "stage": "stopped"}}),
            vec![4],
        ),
        (
            json!({"enrollment": {"campaign_id": c, "ad_id": f.ad_b}}),
            vec![2],
        ),
        (
            json!({"enrollment": {"campaign_id": c, "stage": "new", "ad_id": f.ad_a}}),
            vec![],
        ),
        // Inner nodes.
        (
            json!({"all": [{"tag": "vip"}, {"kind": "person"}, {"any": [attr("score", "gt", json!(4)), {"contact_status": "suppressed"}]}]}),
            vec![1, 4],
        ),
        (
            json!({"any": [{"tag": "lead"}, {"kind": "organization"}]}),
            vec![2, 3, 4],
        ),
        (json!({"not": {"tag": "vip"}}), vec![2, 3, 5]),
        (
            json!({"not": {"any": [{"tag": "vip"}, {"tag": "lead"}]}}),
            vec![3, 5],
        ),
        (
            json!({"all": [{"not": {"not": {"tag": "vip"}}}]}),
            vec![1, 4],
        ),
    ];
    for (rule, expected) in cases {
        assert_eq!(f.members(rule.clone()).await, set(&expected), "{rule}");
    }
    // The hostile values left every table in place.
    assert_eq!(f.w.count("attribution_profiles").await, 5 + 1 + 1);
}

#[tokio::test]
async fn attribution_segments_writes_refuse_foreign_references_and_retry_naturally() {
    let f = Fixture::new().await;
    let c = f.campaign;
    for (rule, expected) in [
        (
            json!({"activity": {"type": "chat.opened", "min_count": 1}}),
            "type_unknown",
        ),
        (
            json!({"activity": {"type": "email.sent", "min_count": 1, "campaign_id": f.foreign_campaign}}),
            "campaign_invalid",
        ),
        (
            json!({"enrollment": {"campaign_id": f.foreign_campaign}}),
            "campaign_invalid",
        ),
        (
            json!({"enrollment": {"campaign_id": c, "ad_id": f.foreign_ad}}),
            "ad_invalid",
        ),
        (
            json!({"enrollment": {"campaign_id": c, "stage": "lost"}}),
            "stage_invalid",
        ),
        (
            json!({"not": {"not": {"not": {"not": {"tag": "vip"}}}}}),
            "rule_invalid",
        ),
        (
            json!({"any": vec![json!({"tag": "vip"}); 33]}),
            "rule_invalid",
        ),
        (
            json!({"attribute": {"key": "score", "op": "gt", "value": "4"}}),
            "rule_invalid",
        ),
    ] {
        let r = f.create("bad", rule.clone()).await;
        assert_eq!(
            code(&r),
            (StatusCode::BAD_REQUEST, Some(expected)),
            "{rule}"
        );
    }
    assert_eq!(f.w.count("attribution_segments").await, 0);
    // Natural retry: the same name and rule returns the segment; another rule conflicts.
    let rule = json!({"enrollment": {"campaign_id": c, "stage": "stopped"}});
    let first = f.create("Stopped", rule.clone()).await;
    assert_eq!(first.0, StatusCode::CREATED, "{}", first.1);
    let again = f.create("Stopped", rule.clone()).await;
    assert_eq!((again.0, &again.1["id"]), (StatusCode::OK, &first.1["id"]));
    assert_eq!(
        code(&f.create("Stopped", json!({"tag": "vip"})).await),
        (StatusCode::CONFLICT, Some("segment_exists"))
    );
    let other = f.create("Vip", json!({"tag": "vip"})).await;
    // PATCH: unchanged is a no-op before the revision check; stale and clashing names conflict.
    let path = format!("/v1/segments/{}", first.1["id"].as_str().unwrap());
    let same =
        f.w.key(
            &f.defs,
            "PATCH",
            &path,
            Some(json!({"revision": 9, "rule": rule})),
        )
        .await;
    assert_eq!(
        (same.0, same.1["revision"].as_i64()),
        (StatusCode::OK, Some(1))
    );
    let stale =
        f.w.key(
            &f.defs,
            "PATCH",
            &path,
            Some(json!({"revision": 9, "name": "New"})),
        )
        .await;
    assert_eq!(code(&stale), (StatusCode::CONFLICT, Some("stale_revision")));
    let clash =
        f.w.key(
            &f.defs,
            "PATCH",
            &path,
            Some(json!({"revision": 1, "name": "Vip"})),
        )
        .await;
    assert_eq!(code(&clash), (StatusCode::CONFLICT, Some("segment_exists")));
    let foreign =
        f.w.key(
            &f.defs,
            "PATCH",
            &path,
            Some(
                json!({"revision": 1, "rule": {"enrollment": {"campaign_id": f.foreign_campaign}}}),
            ),
        )
        .await;
    assert_eq!(
        code(&foreign),
        (StatusCode::BAD_REQUEST, Some("campaign_invalid"))
    );
    let renamed =
        f.w.key(
            &f.defs,
            "PATCH",
            &path,
            Some(json!({"revision": 1, "name": "Stopped now"})),
        )
        .await;
    assert_eq!(
        (
            renamed.0,
            renamed.1["revision"].as_i64(),
            renamed.1["name"].as_str()
        ),
        (StatusCode::OK, Some(2), Some("Stopped now"))
    );
    let audits: i64 =
        sqlx::query_scalar("SELECT count(*) FROM attribution_audit WHERE action LIKE 'segment.%'")
            .fetch_one(f.w.pool())
            .await
            .unwrap();
    assert_eq!(audits, 3, "two creations and one change");
    // A tag that only another store carries matches nothing here.
    assert_eq!(f.members(json!({"tag": "elsewhere"})).await, set(&[]));
    assert_eq!(other.0, StatusCode::CREATED);
}

#[tokio::test]
async fn attribution_segments_access_store_scope_and_cursor_binding() {
    let f = Fixture::new().await;
    let created = f
        .create(
            "Enrolled",
            json!({"enrollment": {"campaign_id": f.campaign}}),
        )
        .await;
    let id = created.1["id"].as_str().unwrap().to_owned();
    let count_path = format!("/v1/segments/{id}/count");
    // Keys: definitions:write writes, profiles:read reads; neither does the other.
    assert_eq!(
        f.w.key(
            &f.reader,
            "POST",
            "/v1/segments",
            Some(json!({"name":"x","rule":{"tag":"vip"}}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        f.w.key(&f.defs, "GET", &count_path, None).await.0,
        StatusCode::FORBIDDEN
    );
    // Users read with `read` and write with `links:manage` in a named store.
    let user = f.w.user("GET", &count_path, None).await;
    assert_eq!(
        (user.0, user.1["count"].as_i64()),
        (StatusCode::OK, Some(3))
    );
    conforms(&schema("SegmentCount"), &user.1);
    conforms(&schema("Segment"), &created.1);
    let store = f.w.store().clone();
    let made =
        f.w.user(
            "POST",
            "/v1/segments",
            Some(json!({"store_id": store, "name": "Mine", "rule": {"tag": "vip"}})),
        )
        .await;
    assert_eq!(made.0, StatusCode::CREATED, "{}", made.1);
    let unnamed =
        f.w.user(
            "POST",
            "/v1/segments",
            Some(json!({"name": "Nowhere", "rule": {"tag": "vip"}})),
        )
        .await;
    assert_eq!(
        code(&unnamed),
        (StatusCode::BAD_REQUEST, Some("store_required"))
    );
    let listed =
        f.w.user(
            "GET",
            &format!("/v1/segments?store_id={}", store.as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(listed.1["items"].as_array().unwrap().len(), 2);
    conforms(&schema("SegmentPage"), &listed.1);
    // Another store's key and another company's segment are not found.
    let foreign_key = Crm::issue(&f.w.c, &json!(f.foreign_store), &["profiles:read"]).await;
    assert_eq!(
        f.w.key(&foreign_key, "GET", &count_path, None).await.0,
        StatusCode::NOT_FOUND
    );
    let alien = f.seed.foreign().await;
    let alien_segment = alien.segment("Alien", json!({"tag": "vip"})).await;
    assert_eq!(
        f.w.key(
            &f.reader,
            "GET",
            &format!("/v1/segments/{alien_segment}/count"),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        f.w.user("GET", &format!("/v1/segments/{alien_segment}"), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    // Cursors are bound to the segment's revision and to the segment.
    let page =
        f.w.key(
            &f.reader,
            "GET",
            &format!("/v1/segments/{id}/profiles?limit=1"),
            None,
        )
        .await;
    let cursor = page.1["next_cursor"].as_str().unwrap().to_owned();
    let other_id = made.1["id"].as_str().unwrap();
    let crossed =
        f.w.key(
            &f.reader,
            "GET",
            &format!("/v1/segments/{other_id}/profiles?cursor={cursor}"),
            None,
        )
        .await;
    assert_eq!(
        code(&crossed),
        (StatusCode::BAD_REQUEST, Some("cursor_invalid"))
    );
    let changed =
        f.w.key(
            &f.defs,
            "PATCH",
            &format!("/v1/segments/{id}"),
            Some(json!({"revision": 1, "rule": {"tag": "vip"}})),
        )
        .await;
    assert_eq!(changed.0, StatusCode::OK);
    let stale =
        f.w.key(
            &f.reader,
            "GET",
            &format!("/v1/segments/{id}/profiles?cursor={cursor}"),
            None,
        )
        .await;
    assert_eq!(
        code(&stale),
        (StatusCode::BAD_REQUEST, Some("cursor_invalid"))
    );
    // Items carry the profile projection, including contact status.
    let vip =
        f.w.key(
            &f.reader,
            "GET",
            &format!("/v1/segments/{id}/profiles"),
            None,
        )
        .await;
    let statuses: BTreeSet<&str> = vip.1["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["contact_status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["allowed", "suppressed"].into_iter().collect());
    assert_eq!(
        code(
            &f.w.key(&f.reader, "GET", &format!("{count_path}?x=1"), None)
                .await
        ),
        (StatusCode::BAD_REQUEST, Some("query_invalid"))
    );
}

#[tokio::test]
async fn attribution_segments_competing_creations_store_one_segment() {
    let f = Fixture::new().await;
    let rule = json!({"tag": "vip"});
    let same = join_all(vec![
        f.create("Race", rule.clone()),
        f.create("Race", rule.clone()),
    ])
    .await;
    let mut codes: Vec<u16> = same.iter().map(|r| r.0.as_u16()).collect();
    codes.sort();
    assert_eq!(codes, [200, 201]);
    assert_eq!(same[0].1["id"], same[1].1["id"]);
    let differing = join_all(vec![
        f.create("Race2", rule.clone()),
        f.create("Race2", json!({"tag": "lead"})),
    ])
    .await;
    let mut codes: Vec<u16> = differing.iter().map(|r| r.0.as_u16()).collect();
    codes.sort();
    assert_eq!(codes, [201, 409]);
    assert_eq!(f.w.count("attribution_segments").await, 2);
}

/// Gate G7: a read that reaches the deadline returns 503 `query_timeout` with no
/// partial result, releases the tenant lock, and the same read succeeds afterwards.
#[tokio::test]
async fn attribution_segments_deadline_refuses_whole_and_releases_the_lock() {
    let f = Fixture::new().await;
    let created = f
        .create(
            "Senders",
            json!({"activity": {"type": "email.sent", "min_count": 1}}),
        )
        .await;
    let path = format!("/v1/segments/{}/count", created.1["id"].as_str().unwrap());
    let mut blocker = f.w.pool().begin().await.unwrap();
    sqlx::query("LOCK TABLE attribution_activities IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let started = std::time::Instant::now();
    let refused = f.w.key(&f.reader, "GET", &path, None).await;
    let waited = started.elapsed();
    assert_eq!(
        code(&refused),
        (StatusCode::SERVICE_UNAVAILABLE, Some("query_timeout")),
        "{}",
        refused.1
    );
    assert!(refused.1.get("count").is_none(), "no partial result");
    assert!(
        waited >= std::time::Duration::from_millis(1900),
        "{waited:?}"
    );
    // The company's writes are not held: a tag write commits at once.
    let tag =
        f.w.key(
            &f.w.key,
            "PUT",
            &format!("/v1/profiles/{}/tags/after-timeout", f.p[2]),
            None,
        )
        .await;
    assert!(tag.0.is_success(), "{}", tag.1);
    blocker.rollback().await.unwrap();
    let ok = f.w.key(&f.reader, "GET", &path, None).await;
    assert_eq!((ok.0, ok.1["count"].as_i64()), (StatusCode::OK, Some(3)));
}

/// A deleted company's segments are refused, then purged with its stores.
#[tokio::test]
async fn attribution_segments_lifecycle_deleted_company_refused_and_purged() {
    let f = Fixture::new().await;
    let created = f.create("Vip", json!({"tag": "vip"})).await;
    let count = format!("/v1/segments/{}/count", created.1["id"].as_str().unwrap());
    assert_eq!(
        f.w.key(&f.reader, "GET", &count, None).await.0,
        StatusCode::OK
    );
    f.w.c
        .f
        .upstream
        .mode
        .store(5, std::sync::atomic::Ordering::Release);
    f.w.c
        .f
        .service
        .refresh(f.w.c.f.upstream.company, None)
        .await
        .unwrap();
    assert!(!f.w.key(&f.reader, "GET", &count, None).await.0.is_success());
    assert!(
        !f.create("Lead", json!({"tag": "lead"}))
            .await
            .0
            .is_success()
    );
    let policy = f.w.c.f._database.config().retention;
    let company = f.w.c.f.upstream.company.0;
    let mut calls = 0;
    while !crate::adapters::retention::batch(f.w.pool(), company, policy)
        .await
        .unwrap()
        .purged
    {
        calls += 1;
        assert!(calls < 40);
    }
    let left: i64 =
        sqlx::query_scalar("SELECT count(*) FROM attribution_segments WHERE company_id=$1")
            .bind(company)
            .fetch_one(f.w.pool())
            .await
            .unwrap();
    assert_eq!(left, 0);
}
