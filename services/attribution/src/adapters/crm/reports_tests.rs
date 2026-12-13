//! Activity analytics and campaign flow over the production router and PostgreSQL
//! (plan 05B). Figures are reconciled with totals computed here from the fixture
//! list, independently of the SQL; funnel and flow figures are stated by hand.
use super::crm_tests::Crm;
use super::segments_tests::{Seed, code, conforms, schema};
use super::*;
use chrono::{DateTime, Duration, SecondsFormat, TimeZone, Utc};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn at(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}
fn rfc(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

const START: &str = "2026-03-20T00:00:00Z";
const END: &str = "2026-04-05T00:00:00Z";

/// One fixture activity. `suspected` is set for clicks only.
#[derive(Clone)]
struct Entry {
    p: usize,
    t: &'static str,
    at: &'static str,
    campaign: bool,
    suppressed: bool,
    suspected: Option<bool>,
}
const fn e(p: usize, t: &'static str, at: &'static str, campaign: bool) -> Entry {
    Entry {
        p,
        t,
        at,
        campaign,
        suppressed: false,
        suspected: None,
    }
}

fn ledger() -> Vec<Entry> {
    vec![
        e(1, "email.sent", "2026-03-21T10:00:00Z", true),
        e(1, "email.replied", "2026-03-22T10:00:00Z", true),
        e(1, "meeting.booked", "2026-03-23T10:00:00Z", true),
        Entry {
            suspected: Some(true),
            ..e(1, "link.clicked", "2026-03-21T10:01:00Z", true)
        },
        e(1, "email.sent", END, true),
        e(2, "email.sent", START, true),
        e(2, "meeting.booked", "2026-03-22T10:00:00Z", true),
        Entry {
            suppressed: true,
            ..e(2, "email.sent", "2026-03-26T10:00:00Z", true)
        },
        e(2, "email.replied", "2026-03-19T23:59:59Z", true),
        // P3 replies before it is sent anything; P4 books before it replies.
        e(3, "email.replied", "2026-03-20T12:00:00Z", true),
        e(3, "email.sent", "2026-03-21T10:00:00Z", true),
        e(3, "meeting.booked", "2026-03-25T10:00:00Z", true),
        Entry {
            suspected: Some(false),
            ..e(3, "link.clicked", "2026-03-22T10:00:00Z", true)
        },
        e(4, "email.sent", "2026-03-21T10:00:00Z", true),
        e(4, "meeting.booked", "2026-03-22T10:00:00Z", true),
        e(4, "email.replied", "2026-03-23T10:00:00Z", true),
        e(5, "email.sent", "2026-03-24T10:00:00Z", true),
        e(6, "email.sent", "2026-03-24T10:00:00Z", true),
        // Around the Berlin change to summer time on 2026-03-29 (01:00 UTC).
        e(6, "email.sent", "2026-03-28T23:30:00Z", false),
        e(6, "email.sent", "2026-03-29T21:30:00Z", false),
        e(6, "email.sent", "2026-03-29T22:30:00Z", false),
    ]
}

struct Ledger {
    w: Crm,
    seed: Seed,
    analyst: String,
    profiles: [Uuid; 6],
    campaign: Uuid,
    ad_a: Uuid,
    ad_b: Uuid,
    p5_enrollment: Uuid,
    segment: Uuid,
    foreign_segment: Uuid,
    foreign_campaign: Uuid,
}

#[derive(Debug, PartialEq, Default)]
struct Figures {
    activities: i64,
    profiles: i64,
    suppressed_outbound: i64,
    suspected_clicks: i64,
}

impl Ledger {
    async fn new() -> Self {
        let w = Crm::new().await;
        let seed = Seed::of(&w);
        let analyst = Crm::issue(&w.c, &w.store().clone(), &["analytics:read"]).await;
        for (name, channel, direction) in [
            ("email.sent", "email", "outbound"),
            ("email.replied", "email", "inbound"),
            ("meeting.booked", "calendar", "inbound"),
            ("link.clicked", "email", "inbound"),
        ] {
            seed.activity_type(name, channel, direction).await;
        }
        let campaign = seed.campaign(&["new"], &[]).await;
        let ad_a = seed.ad(campaign).await;
        let ad_b = seed.ad(campaign).await;
        let mut profiles = [Uuid::nil(); 6];
        for p in &mut profiles {
            *p = seed.profile("person", json!({})).await;
        }
        seed.tag(profiles[0], "vip").await;
        seed.tag(profiles[2], "vip").await;
        let entered = at("2026-03-01T00:00:00Z");
        seed.enroll(campaign, profiles[0], Some(ad_a), entered)
            .await;
        seed.enroll(campaign, profiles[1], Some(ad_a), entered)
            .await;
        seed.enroll(campaign, profiles[2], Some(ad_b), entered)
            .await;
        seed.enroll(campaign, profiles[3], Some(ad_b), entered)
            .await;
        let p5_enrollment = seed.enroll(campaign, profiles[4], None, entered).await;
        for entry in ledger() {
            let properties = match entry.suspected {
                Some(s) => json!({"scanner_suspected": s, "scanner_rule": 1}),
                None => json!({}),
            };
            seed.activity(
                profiles[entry.p - 1],
                entry.t,
                at(entry.at),
                entry.campaign.then_some(campaign),
                None,
                properties,
                entry.suppressed,
            )
            .await;
        }
        let segment = seed.segment("VIP", json!({"tag": "vip"})).await;
        let other = seed
            .with_store(Uuid::parse_str(w.second_store().await["id"].as_str().unwrap()).unwrap());
        let foreign_segment = other.segment("VIP", json!({"tag": "vip"})).await;
        let foreign_campaign = other.campaign(&["new"], &[]).await;
        Self {
            w,
            seed,
            analyst,
            profiles,
            campaign,
            ad_a,
            ad_b,
            p5_enrollment,
            segment,
            foreign_segment,
            foreign_campaign,
        }
    }

    fn variant(&self, p: usize, adopted: bool) -> Option<String> {
        match p {
            1 | 2 => Some(self.ad_a.to_string()),
            3 | 4 => Some(self.ad_b.to_string()),
            5 if adopted => Some(self.ad_a.to_string()),
            _ => None,
        }
    }

    async fn get(&self, query: &str) -> (StatusCode, Value) {
        self.w
            .key(
                &self.analyst,
                "GET",
                &format!("/v1/activity-analytics?start={START}&end={END}&{query}"),
                None,
            )
            .await
    }

    /// Groups of a successful answer, by group key.
    async fn groups(&self, query: &str) -> BTreeMap<Option<String>, Value> {
        let r = self.get(query).await;
        assert_eq!(r.0, StatusCode::OK, "{query}: {}", r.1);
        assert!(r.1["next_cursor"].is_null());
        r.1["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| (g["group"].as_str().map(String::from), g.clone()))
            .collect()
    }
}

/// Independently computed figures per group.
fn expected(
    entries: &[Entry],
    keep: impl Fn(&Entry) -> bool,
    key: impl Fn(&Entry) -> Option<String>,
) -> BTreeMap<Option<String>, Figures> {
    let (start, end) = (at(START), at(END));
    let mut people: BTreeMap<Option<String>, BTreeSet<usize>> = BTreeMap::new();
    let mut out: BTreeMap<Option<String>, Figures> = BTreeMap::new();
    for entry in entries
        .iter()
        .filter(|x| at(x.at) >= start && at(x.at) < end && keep(x))
    {
        let k = key(entry);
        let f = out.entry(k.clone()).or_default();
        let suspected = entry.t == "link.clicked" && entry.suspected != Some(false);
        if suspected {
            f.suspected_clicks += 1;
        } else {
            f.activities += 1;
            people.entry(k.clone()).or_default().insert(entry.p);
        }
        if entry.t == "email.sent" && entry.suppressed {
            f.suppressed_outbound += 1;
        }
    }
    for (k, f) in &mut out {
        f.profiles = people.get(k).map_or(0, |s| s.len() as i64);
    }
    out
}

fn figures(g: &Value) -> Figures {
    Figures {
        activities: g["activities"].as_i64().unwrap(),
        profiles: g["profiles"].as_i64().unwrap(),
        suppressed_outbound: g["suppressed_outbound"].as_i64().unwrap(),
        suspected_clicks: g["suspected_clicks"].as_i64().unwrap(),
    }
}

fn reconcile(
    actual: &BTreeMap<Option<String>, Value>,
    wanted: &BTreeMap<Option<String>, Figures>,
    what: &str,
) {
    let got: BTreeMap<Option<String>, Figures> = actual
        .iter()
        .map(|(k, g)| (k.clone(), figures(g)))
        .collect();
    assert_eq!(&got, wanted, "{what}");
}

fn steps(g: &Value) -> Vec<i64> {
    g["funnel"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["profiles"].as_i64().unwrap())
        .collect()
}

#[tokio::test]
async fn attribution_activity_analytics_reconcile_with_the_ledger() {
    let l = Ledger::new().await;
    let all = ledger();
    let c = l.campaign;
    // Overall, by type, by campaign, by day in Berlin, and limited to a segment.
    reconcile(
        &l.groups("timezone=UTC").await,
        &expected(&all, |_| true, |_| None),
        "overall",
    );
    reconcile(
        &l.groups("timezone=UTC&group_by=type").await,
        &expected(&all, |_| true, |x| Some(x.t.into())),
        "type",
    );
    reconcile(
        &l.groups("timezone=UTC&group_by=channel").await,
        &expected(
            &all,
            |_| true,
            |x| {
                Some(
                    if x.t == "meeting.booked" {
                        "calendar"
                    } else {
                        "email"
                    }
                    .into(),
                )
            },
        ),
        "channel",
    );
    reconcile(
        &l.groups("timezone=UTC&group_by=campaign").await,
        &expected(&all, |_| true, |x| x.campaign.then(|| c.to_string())),
        "campaign",
    );
    let berlin = chrono_tz::Europe::Berlin;
    let by_day = l.groups("timezone=Europe/Berlin&group_by=day").await;
    reconcile(
        &by_day,
        &expected(
            &all,
            |_| true,
            |x| {
                Some(
                    at(x.at)
                        .with_timezone(&berlin)
                        .format("%Y-%m-%d")
                        .to_string(),
                )
            },
        ),
        "day",
    );
    // Around the change to summer time: 23:30 UTC on the 28th is the 29th; 21:30
    // UTC on the 29th is still the 29th; 22:30 UTC on the 29th is the 30th.
    assert_eq!(by_day[&Some("2026-03-29".into())]["activities"], 2);
    assert_eq!(by_day[&Some("2026-03-30".into())]["activities"], 1);
    let utc_days = l.groups("timezone=UTC&group_by=day").await;
    assert_eq!(utc_days[&Some("2026-03-28".into())]["activities"], 1);
    assert_eq!(
        utc_days[&Some("2026-03-20".into())]["activities"],
        2,
        "start is included"
    );
    assert!(
        !utc_days.contains_key(&Some("2026-04-05".into())),
        "end is excluded"
    );
    let vip = format!("timezone=UTC&segment_id={}", l.segment);
    reconcile(
        &l.groups(&vip).await,
        &expected(&all, |x| x.p == 1 || x.p == 3, |_| None),
        "segment",
    );
    // Filters.
    reconcile(
        &l.groups("timezone=UTC&type=email.sent").await,
        &expected(&all, |x| x.t == "email.sent", |_| None),
        "type filter",
    );
    reconcile(
        &l.groups("timezone=UTC&direction=inbound").await,
        &expected(&all, |x| x.t != "email.sent", |_| None),
        "direction filter",
    );
    reconcile(
        &l.groups("timezone=UTC&channel=calendar").await,
        &expected(&all, |x| x.t == "meeting.booked", |_| None),
        "channel filter",
    );
    // RA1: the variant is the enrollment's; a profile without one groups under null.
    let by_variant = format!("timezone=UTC&campaign_id={c}&group_by=variant");
    reconcile(
        &l.groups(&by_variant).await,
        &expected(&all, |x| x.campaign, |x| l.variant(x.p, false)),
        "variant",
    );
    let only_b = format!("timezone=UTC&campaign_id={c}&ad_id={}", l.ad_b);
    reconcile(
        &l.groups(&only_b).await,
        &expected(&all, |x| x.campaign && (x.p == 3 || x.p == 4), |_| None),
        "variant filter",
    );
    sqlx::query("UPDATE attribution_enrollments SET ad_id=$1 WHERE id=$2")
        .bind(l.ad_a)
        .bind(l.p5_enrollment)
        .execute(l.w.pool())
        .await
        .unwrap();
    reconcile(
        &l.groups(&by_variant).await,
        &expected(&all, |x| x.campaign, |x| l.variant(x.p, true)),
        "variant adopted later",
    );
}

#[tokio::test]
async fn attribution_activity_analytics_rates_and_funnels_by_variant() {
    let l = Ledger::new().await;
    let c = l.campaign;
    let (a, b) = (Some(l.ad_a.to_string()), Some(l.ad_b.to_string()));
    let rate = |g: &Value| {
        (
            g["rate"]["numerator_profiles"].as_i64().unwrap(),
            g["rate"]["denominator_profiles"].as_i64().unwrap(),
            g["rate"]["period_rate"].as_f64(),
        )
    };
    let groups = l.groups(&format!("timezone=UTC&campaign_id={c}&group_by=variant&rate_numerator=email.replied&rate_denominator=email.sent")).await;
    assert_eq!(rate(&groups[&a]), (1, 2, Some(0.5)));
    assert_eq!(rate(&groups[&b]), (2, 2, Some(1.0)));
    assert_eq!(
        rate(&groups[&None]),
        (0, 2, Some(0.0)),
        "a real zero has a denominator"
    );
    // A zero denominator is null, never zero; a period rate may exceed one.
    let groups = l.groups(&format!("timezone=UTC&campaign_id={c}&group_by=variant&rate_numerator=email.replied&rate_denominator=link.clicked")).await;
    assert_eq!(
        rate(&groups[&a]),
        (1, 0, None),
        "P1's only click is suspected"
    );
    assert_eq!(rate(&groups[&b]), (2, 1, Some(2.0)));
    assert_eq!(rate(&groups[&None]), (0, 0, None));
    // RA2: the chain. P3 replied before being sent anything; P4 booked before replying.
    let funnel = format!(
        "timezone=UTC&campaign_id={c}&group_by=variant&funnel=email.sent,email.replied,meeting.booked"
    );
    let whole = l
        .get(&format!(
            "{funnel}&rate_numerator=email.replied&rate_denominator=email.sent"
        ))
        .await
        .1;
    conforms(&schema("ActivityAnalytics"), &whole);
    for g in whole["groups"].as_array().unwrap() {
        conforms(&schema("ActivityGroup"), g);
        conforms(&schema("ActivityGroup")["properties"]["rate"], &g["rate"]);
    }
    let groups = l.groups(&funnel).await;
    assert_eq!(steps(&groups[&a]), [2, 1, 1]);
    assert_eq!(steps(&groups[&b]), [2, 1, 0]);
    assert_eq!(steps(&groups[&None]), [2, 0, 0]);
    let overall = l
        .groups("timezone=UTC&funnel=email.sent,email.replied,meeting.booked")
        .await;
    assert_eq!(steps(&overall[&None]), [6, 2, 1]);
    let types: Vec<&str> = overall[&None]["funnel"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["email.sent", "email.replied", "meeting.booked"]);
    assert!(overall[&None]["funnel"][0].get("percent").is_none());
    // A suspected click is not a funnel step; P3's unsuspected click is.
    let clicks = l
        .groups("timezone=UTC&funnel=email.sent,link.clicked")
        .await;
    assert_eq!(steps(&clicks[&None]), [6, 1]);
    // RA1: adopting a variant later moves P5's earlier activity under it.
    sqlx::query("UPDATE attribution_enrollments SET ad_id=$1 WHERE id=$2")
        .bind(l.ad_a)
        .bind(l.p5_enrollment)
        .execute(l.w.pool())
        .await
        .unwrap();
    let groups = l.groups(&funnel).await;
    assert_eq!(steps(&groups[&a]), [3, 1, 1]);
    assert_eq!(steps(&groups[&None]), [1, 0, 0]);
    // A segment limits the funnel's profiles (P1 and P3).
    let groups = l
        .groups(&format!(
            "timezone=UTC&segment_id={}&funnel=email.sent,email.replied,meeting.booked",
            l.segment
        ))
        .await;
    assert_eq!(steps(&groups[&None]), [2, 1, 1]);
}

#[tokio::test]
async fn attribution_activity_analytics_refusals_access_paging_and_export() {
    let l = Ledger::new().await;
    let c = l.campaign;
    for (query, expected) in [
        ("timezone=UTC&group_by=variant".to_owned(), "campaign_required"),
        (format!("timezone=UTC&segment_id={}", l.foreign_segment), "segment_invalid"),
        (format!("timezone=UTC&segment_id={}", Uuid::new_v4()), "segment_invalid"),
        (format!("timezone=UTC&campaign_id={}", l.foreign_campaign), "campaign_invalid"),
        (format!("timezone=UTC&campaign_id={c}&ad_id={}", Uuid::new_v4()), "ad_invalid"),
        ("timezone=UTC&rate_numerator=email.replied&rate_denominator=email.sent&channel=email".into(), "rate_filter"),
        ("timezone=UTC&rate_numerator=email.replied&rate_denominator=email.sent&direction=inbound".into(), "rate_filter"),
        ("timezone=UTC&funnel=email.sent,email.replied&direction=outbound".into(), "funnel_filter"),
        ("timezone=UTC&funnel=email.sent,email.replied&group_by=day".into(), "funnel_grouping"),
        ("timezone=UTC&rate_numerator=email.replied&rate_denominator=email.sent&group_by=type".into(), "rate_grouping"),
        ("timezone=Nowhere/City".into(), "timezone_invalid"),
        ("timezone=UTC&unknown=1".into(), "query_invalid"),
        ("timezone=UTC&type=email.sent&type=email.replied".into(), "query_invalid"),
    ] {
        assert_eq!(code(&l.get(&query).await), (StatusCode::BAD_REQUEST, Some(expected)), "{query}");
    }
    // Access: analytics:read keys and `read` users in a named store; other keys refused.
    let path = format!("/v1/activity-analytics?start={START}&end={END}&timezone=UTC");
    let profiles_key = Crm::issue(&l.w.c, &l.w.store().clone(), &["profiles:read"]).await;
    assert_eq!(
        l.w.key(&profiles_key, "GET", &path, None).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        code(&l.w.user("GET", &path, None).await),
        (StatusCode::BAD_REQUEST, Some("store_required"))
    );
    let store = l.w.store().as_str().unwrap().to_owned();
    let user =
        l.w.user("GET", &format!("{path}&store_id={store}"), None)
            .await;
    assert_eq!(
        (user.0, user.1["groups"][0]["activities"].as_i64()),
        (StatusCode::OK, Some(18))
    );
    assert_eq!(user.1["store_id"], json!(store));
    // Paging by day: every page together equals the single answer; cursors are bound.
    let whole = l
        .get("timezone=Europe/Berlin&group_by=day&limit=100")
        .await
        .1["groups"]
        .clone();
    let mut paged = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let q = match &cursor {
            Some(c) => format!("timezone=Europe/Berlin&group_by=day&limit=3&cursor={c}"),
            None => "timezone=Europe/Berlin&group_by=day&limit=3".into(),
        };
        let r = l.get(&q).await;
        paged.extend(r.1["groups"].as_array().unwrap().clone());
        match r.1["next_cursor"].as_str() {
            Some(c) => cursor = Some(c.to_owned()),
            None => break,
        }
    }
    assert_eq!(Value::Array(paged), whole);
    let first = l.get("timezone=Europe/Berlin&group_by=day&limit=3").await;
    let token = first.1["next_cursor"].as_str().unwrap();
    assert_eq!(
        code(
            &l.get(&format!("timezone=UTC&group_by=day&limit=3&cursor={token}"))
                .await
        ),
        (StatusCode::BAD_REQUEST, Some("cursor_invalid"))
    );
    // Export: the same rows as CSV, quoted text, numbers plain; no pagination.
    let export = |q: &str| {
        let request = Request::builder()
            .uri(format!(
                "/v1/activity-analytics/export?start={START}&end={END}&{q}"
            ))
            .header("authorization", format!("Bearer {}", l.analyst))
            .body(Body::empty())
            .unwrap();
        let app = l.w.c.f.app.clone();
        async move {
            let r = app.oneshot(request).await.unwrap();
            let status = r.status();
            let content_type = r
                .headers()
                .get("content-type")
                .map(|v| v.to_str().unwrap().to_owned());
            let body = axum::body::to_bytes(r.into_body(), 4 * 1024 * 1024)
                .await
                .unwrap();
            (
                status,
                content_type,
                String::from_utf8(body.to_vec()).unwrap(),
            )
        }
    };
    let funnel = format!(
        "timezone=UTC&campaign_id={c}&group_by=variant&rate_numerator=email.replied&rate_denominator=email.sent&funnel=email.sent,email.replied,meeting.booked"
    );
    let (status, content_type, csv) = export(&funnel).await;
    assert_eq!(
        (status, content_type.as_deref()),
        (StatusCode::OK, Some("text/csv; charset=utf-8"))
    );
    let json_groups = l.get(&funnel).await.1["groups"].as_array().unwrap().clone();
    let lines: Vec<&str> = csv.trim_end().split("\r\n").collect();
    assert_eq!(
        lines[0],
        "group_by,group,activities,profiles,suppressed_outbound,suspected_clicks,rate_numerator_type,rate_denominator_type,numerator_profiles,denominator_profiles,period_rate,funnel_1_type,funnel_1_profiles,funnel_2_type,funnel_2_profiles,funnel_3_type,funnel_3_profiles"
    );
    assert_eq!(lines.len(), json_groups.len() + 1);
    for (line, g) in lines[1..].iter().zip(&json_groups) {
        let f = steps(g);
        let rate = g["rate"]["period_rate"]
            .as_f64()
            .map(|v| v.to_string())
            .unwrap_or_default();
        let wanted = format!(
            "\"variant\",\"{}\",{},{},{},{},\"email.replied\",\"email.sent\",{},{},{},\"email.sent\",{},\"email.replied\",{},\"meeting.booked\",{}",
            g["group"].as_str().unwrap_or(""),
            g["activities"],
            g["profiles"],
            g["suppressed_outbound"],
            g["suspected_clicks"],
            g["rate"]["numerator_profiles"],
            g["rate"]["denominator_profiles"],
            rate,
            f[0],
            f[1],
            f[2]
        );
        assert_eq!(*line, wanted);
    }
    assert_eq!(
        export("timezone=UTC&limit=5").await.0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn attribution_activity_analytics_export_refuses_more_than_ten_thousand_rows() {
    let l = Ledger::new().await;
    // 10,001 campaigns, each with one activity in 2025.
    sqlx::query("WITH c AS (INSERT INTO attribution_campaigns(id,company_id,store_id,name) SELECT gen_random_uuid(),$1,$2,'Bulk' FROM generate_series(1,10001) RETURNING id) \
        INSERT INTO attribution_activities(id,company_id,store_id,profile_id,type_id,type_name,type_revision,channel,direction,occurred_at,campaign_id,campaign_name,properties,actor_kind,actor_id,activity_key,fingerprint,suppressed_at_write) \
        SELECT gen_random_uuid(),$1,$2,$3,t.id,t.name,1,t.channel,t.direction,'2025-06-01T00:00:00Z',c.id,'Bulk','{}','merchant',gen_random_uuid(),'bulk:'||c.id,decode(repeat('00',32),'hex'),false \
        FROM c CROSS JOIN attribution_activity_types t WHERE t.company_id=$1 AND t.store_id=$2 AND t.name='email.sent'")
        .bind(l.seed.company).bind(l.seed.store).bind(l.profiles[0])
        .execute(l.w.pool()).await.unwrap();
    let range =
        "start=2025-05-15T00:00:00Z&end=2025-06-15T00:00:00Z&timezone=UTC&group_by=campaign";
    let r =
        l.w.key(
            &l.analyst,
            "GET",
            &format!("/v1/activity-analytics/export?{range}"),
            None,
        )
        .await;
    assert_eq!(
        code(&r),
        (StatusCode::BAD_REQUEST, Some("export_too_large"))
    );
    let page =
        l.w.key(
            &l.analyst,
            "GET",
            &format!("/v1/activity-analytics?{range}&limit=100"),
            None,
        )
        .await;
    assert_eq!(
        (page.0, page.1["groups"].as_array().unwrap().len()),
        (StatusCode::OK, 100)
    );
    assert!(page.1["next_cursor"].is_string());
}

struct FlowFixture {
    w: Crm,
    reader: String,
    campaign: Uuid,
    ad_a: Uuid,
    ad_b: Uuid,
    segment: Uuid,
    foreign_segment: Uuid,
    start: DateTime<Utc>,
}

impl FlowFixture {
    async fn new() -> Self {
        let w = Crm::new().await;
        let seed = Seed::of(&w);
        let reader = Crm::issue(&w.c, &w.store().clone(), &["analytics:read"]).await;
        let campaign = seed
            .campaign(&["new", "talk", "demo", "won", "lost"], &["won", "lost"])
            .await;
        let ad_a = seed.ad(campaign).await;
        let ad_b = seed.ad(campaign).await;
        let t = Utc.timestamp_opt(Utc::now().timestamp(), 0).unwrap() - Duration::days(10);
        let d = |i: i64| t + Duration::days(i);
        let mut p = Vec::new();
        for _ in 0..7 {
            p.push(seed.profile("person", json!({})).await);
        }
        seed.tag(p[0], "flow").await;
        seed.tag(p[2], "flow").await;
        // E1 skips `talk`; E2 moves back and re-enters `talk`; E3 is stopped; E4 has
        // no stage; E5 starts in a stage that is no longer listed.
        let e1 = seed.enroll(campaign, p[0], Some(ad_a), t).await;
        for (stage, day) in [("new", 0), ("demo", 1), ("won", 3)] {
            seed.move_to(e1, stage, d(day)).await;
        }
        let e2 = seed.enroll(campaign, p[1], Some(ad_a), t).await;
        for (stage, day) in [("new", 0), ("talk", 2), ("new", 3), ("talk", 4)] {
            seed.move_to(e2, stage, d(day)).await;
        }
        let e3 = seed.enroll(campaign, p[2], Some(ad_b), t).await;
        seed.move_to(e3, "new", d(0)).await;
        seed.move_to(e3, "stopped", d(1)).await;
        seed.enroll(campaign, p[3], Some(ad_b), t).await;
        let e5 = seed.enroll(campaign, p[4], Some(ad_a), t).await;
        seed.move_to(e5, "legacy", d(0)).await;
        seed.move_to(e5, "new", d(1)).await;
        // Outside the entry interval: one second before it, and at its end.
        let e6 = seed
            .enroll(campaign, p[5], Some(ad_a), t - Duration::seconds(1))
            .await;
        seed.move_to(e6, "new", d(0)).await;
        seed.enroll(campaign, p[6], Some(ad_a), t + Duration::days(15))
            .await;
        let segment = seed.segment("Flow", json!({"tag": "flow"})).await;
        let other = seed
            .with_store(Uuid::parse_str(w.second_store().await["id"].as_str().unwrap()).unwrap());
        let foreign_segment = other.segment("Flow", json!({"tag": "flow"})).await;
        Self {
            w,
            reader,
            campaign,
            ad_a,
            ad_b,
            segment,
            foreign_segment,
            start: t,
        }
    }
    async fn flow(&self, extra: &str) -> (StatusCode, Value) {
        let path = format!(
            "/v1/campaigns/{}/flow?start={}&end={}&timezone=Europe/Berlin{extra}",
            self.campaign,
            rfc(self.start),
            rfc(self.start + Duration::days(15))
        );
        self.w.key(&self.reader, "GET", &path, None).await
    }
}

/// (stage, listed, final, entered, now, median ended, median waiting)
type StageRow<'a> = (&'a str, bool, bool, i64, i64, Option<f64>, Option<f64>);

fn assert_stages(flow: &Value, wanted: &[StageRow]) {
    let stages = flow["stages"].as_array().unwrap();
    assert_eq!(stages.len(), wanted.len(), "{flow}");
    for (s, w) in stages.iter().zip(wanted) {
        assert_eq!(
            (
                s["stage"].as_str().unwrap(),
                s["listed"].as_bool().unwrap(),
                s["final"].as_bool().unwrap(),
                s["entered"].as_i64().unwrap(),
                s["now"].as_i64().unwrap()
            ),
            (w.0, w.1, w.2, w.3, w.4),
            "{s}"
        );
        for (field, value) in [("median_days_ended", w.5), ("median_days_waiting", w.6)] {
            match value {
                None => assert!(s[field].is_null(), "{field} of {s}"),
                // Waiting stays run to the statement clock; allow a few minutes.
                Some(v) => assert!(
                    (s[field].as_f64().unwrap() - v).abs() < 0.01,
                    "{field} of {s}"
                ),
            }
        }
    }
}

fn moves(flow: &Value) -> Vec<(String, String, i64, f64)> {
    flow["moves"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["from"].as_str().unwrap().into(),
                m["to"].as_str().unwrap().into(),
                m["enrollments"].as_i64().unwrap(),
                m["share"].as_f64().unwrap(),
            )
        })
        .collect()
}
fn mv(from: &str, to: &str, n: i64, share: f64) -> (String, String, i64, f64) {
    (from.into(), to.into(), n, share)
}

#[tokio::test]
async fn attribution_campaign_flow_reconciles_stays_moves_and_filters_by_hand() {
    let f = FlowFixture::new().await;
    let r = f.flow("").await;
    assert_eq!(r.0, StatusCode::OK, "{}", r.1);
    let flow = &r.1;
    let contract = schema("CampaignFlow");
    conforms(&contract, flow);
    for s in flow["stages"].as_array().unwrap() {
        conforms(&contract["properties"]["stages"]["items"], s);
    }
    for m in flow["moves"].as_array().unwrap() {
        conforms(&contract["properties"]["moves"]["items"], m);
    }
    assert_eq!(
        (flow["cohort"].as_i64(), flow["no_stage"].as_i64()),
        (Some(5), Some(1))
    );
    assert_eq!(flow["timezone"], "Europe/Berlin");
    assert_eq!(flow["unlisted_truncated"], false);
    assert_stages(
        flow,
        &[
            // new: E1 1d, E2 2d and 1d, E3 1d ended; E5 waits from day 1.
            ("new", true, false, 4, 1, Some(1.0), Some(9.0)),
            ("talk", true, false, 1, 1, Some(1.0), Some(6.0)),
            ("demo", true, false, 1, 0, Some(2.0), None),
            ("won", true, true, 1, 1, None, Some(7.0)),
            ("lost", true, true, 0, 0, None, None),
            ("stopped", true, true, 1, 1, None, Some(9.0)),
            ("legacy", false, false, 1, 0, Some(1.0), None),
        ],
    );
    // RA3: E2 moved new→talk twice and counts once; backward moves are their own arrows.
    assert_eq!(
        moves(flow),
        [
            mv("new", "talk", 1, 0.25),
            mv("new", "demo", 1, 0.25),
            mv("new", "stopped", 1, 0.25),
            mv("talk", "new", 1, 1.0),
            mv("demo", "won", 1, 1.0),
            mv("legacy", "new", 1, 1.0),
        ]
    );
    // One variant: E1, E2, E5.
    let a = f.flow(&format!("&ad_id={}", f.ad_a)).await.1;
    assert_eq!(
        (a["cohort"].as_i64(), a["no_stage"].as_i64()),
        (Some(3), Some(0))
    );
    assert_stages(
        &a,
        &[
            ("new", true, false, 3, 1, Some(1.0), Some(9.0)),
            ("talk", true, false, 1, 1, Some(1.0), Some(6.0)),
            ("demo", true, false, 1, 0, Some(2.0), None),
            ("won", true, true, 1, 1, None, Some(7.0)),
            ("lost", true, true, 0, 0, None, None),
            ("stopped", true, true, 0, 0, None, None),
            ("legacy", false, false, 1, 0, Some(1.0), None),
        ],
    );
    let b = f.flow(&format!("&ad_id={}", f.ad_b)).await.1;
    assert_eq!(
        (b["cohort"].as_i64(), b["no_stage"].as_i64()),
        (Some(2), Some(1))
    );
    assert_eq!(moves(&b), [mv("new", "stopped", 1, 1.0)]);
    // A segment evaluated now: E1 and E3.
    let s = f.flow(&format!("&segment_id={}", f.segment)).await.1;
    assert_eq!(
        (s["cohort"].as_i64(), s["no_stage"].as_i64()),
        (Some(2), Some(0))
    );
    assert_eq!(
        moves(&s),
        [
            mv("new", "demo", 1, 0.5),
            mv("new", "stopped", 1, 0.5),
            mv("demo", "won", 1, 1.0)
        ]
    );
    // Interval edges: an entry at the start is included (above); one second earlier
    // and one at the end are not. Moving the start by a second drops all five.
    let later = format!(
        "/v1/campaigns/{}/flow?start={}&end={}&timezone=UTC",
        f.campaign,
        rfc(f.start + Duration::seconds(1)),
        rfc(f.start + Duration::days(16))
    );
    let shifted = f.w.key(&f.reader, "GET", &later, None).await.1;
    assert_eq!(
        shifted["cohort"].as_i64(),
        Some(1),
        "only the entry at the old end"
    );
    // Refusals and access.
    assert_eq!(
        code(&f.flow(&format!("&segment_id={}", f.foreign_segment)).await),
        (StatusCode::BAD_REQUEST, Some("segment_invalid"))
    );
    assert_eq!(
        code(&f.flow(&format!("&ad_id={}", Uuid::new_v4())).await),
        (StatusCode::BAD_REQUEST, Some("ad_invalid"))
    );
    assert_eq!(
        code(&f.flow("&timezone=UTC").await),
        (StatusCode::BAD_REQUEST, Some("query_invalid"))
    );
    let missing = format!(
        "/v1/campaigns/{}/flow?start={}&end={}&timezone=UTC",
        Uuid::new_v4(),
        rfc(f.start),
        rfc(f.start + Duration::days(1))
    );
    assert_eq!(
        f.w.key(&f.reader, "GET", &missing, None).await.0,
        StatusCode::NOT_FOUND
    );
    let user = f.w.user("GET", &later, None).await;
    assert_eq!(user.1["cohort"].as_i64(), Some(1));
}
