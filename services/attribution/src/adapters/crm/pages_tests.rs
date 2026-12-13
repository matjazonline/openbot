//! Customer-record pages over the production router, a real session and PostgreSQL
//! (plan 05C, gate B2 H5). Figures are stated by hand from the fixture.
use super::crm_tests::Crm;
use super::segments_tests::Seed;
use super::*;
use chrono::{Duration, TimeZone, Utc};
use serde_json::{Value, json};

pub(crate) async fn page(w: &Crm, path: &str) -> (StatusCode, String) {
    let r =
        w.c.f
            .app
            .clone()
            .oneshot(w.c.f.request(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
    let status = r.status();
    let bytes = axum::body::to_bytes(r.into_body(), 4_000_000)
        .await
        .unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

/// The cursor of the page's "Next page" link, decoded from its href.
fn next(html: &str) -> Option<String> {
    let at = html.find("&amp;cursor=")? + "&amp;cursor=".len();
    let end = html[at..].find('"')?;
    Some(html[at..at + end].to_owned())
}

pub(crate) struct Fixture {
    pub(crate) w: Crm,
    pub(crate) seed: Seed,
    pub(crate) company: Uuid,
    pub(crate) store: Uuid,
    pub(crate) campaign: Uuid,
    pub(crate) ad: Uuid,
    pub(crate) p: Vec<Uuid>,
    pub(crate) segment: Uuid,
    pub(crate) start: chrono::DateTime<Utc>,
}

impl Fixture {
    /// One campaign (`new`, final `won`): P0 new→won, P1 new, P2 new→stopped, P3 no
    /// stage, all through one variant; P0 and P2 tagged `flow`; one email sent to P0.
    async fn new() -> Self {
        Self::on(Crm::new().await).await
    }
    pub(crate) async fn on(w: Crm) -> Self {
        let seed = Seed::of(&w);
        let company = w.c.f.upstream.company.0;
        let store = w.store_id().0;
        let campaign = seed.campaign(&["new", "won"], &["won"]).await;
        let ad = seed.ad(campaign).await;
        let t = Utc.timestamp_opt(Utc::now().timestamp(), 0).unwrap() - Duration::days(5);
        let mut p = Vec::new();
        for _ in 0..4 {
            p.push(seed.profile("person", json!({})).await);
        }
        sqlx::query("UPDATE attribution_profiles SET display_name='Ann <script>',attributes='{\"plan\":\"<b>gold</b>\"}' WHERE id=$1")
            .bind(p[0]).execute(w.pool()).await.unwrap();
        seed.email(p[0], "ann@example.com").await;
        seed.tag(p[0], "flow").await;
        seed.tag(p[2], "flow").await;
        let e0 = seed.enroll(campaign, p[0], Some(ad), t).await;
        seed.move_to(e0, "new", t + Duration::hours(1)).await;
        seed.move_to(e0, "won", t + Duration::days(1)).await;
        let e1 = seed.enroll(campaign, p[1], Some(ad), t).await;
        seed.move_to(e1, "new", t + Duration::hours(1)).await;
        let e2 = seed.enroll(campaign, p[2], Some(ad), t).await;
        seed.move_to(e2, "new", t + Duration::hours(1)).await;
        seed.move_to(e2, "stopped", t + Duration::days(2)).await;
        seed.enroll(campaign, p[3], Some(ad), t).await;
        seed.activity_type("email.sent", "email", "outbound").await;
        seed.activity(
            p[0],
            "email.sent",
            t + Duration::days(1),
            Some(campaign),
            Some(ad),
            json!({"subject": "<i>Hello</i>"}),
            false,
        )
        .await;
        let segment = seed.segment("Flow <seg>", json!({"tag": "flow"})).await;
        Self {
            w,
            seed,
            company,
            store,
            campaign,
            ad,
            p,
            segment,
            start: t,
        }
    }
    pub(crate) fn scope(&self) -> String {
        format!("company_id={}&store_id={}", self.company, self.store)
    }
    fn period(&self) -> String {
        format!(
            "start_date={}&end_date={}&timezone=UTC",
            (self.start - Duration::days(1)).date_naive(),
            (self.start + Duration::days(10)).date_naive()
        )
    }
    async fn get(&self, path: &str) -> (StatusCode, String) {
        page(&self.w, path).await
    }
    async fn members(&self, stage: &str, mode: &str, extra: &str) -> (StatusCode, String) {
        self.get(&format!(
            "/crm/campaigns/{}/flow/members?{}&{}&stage={stage}&mode={mode}{extra}",
            self.campaign,
            self.scope(),
            self.period()
        ))
        .await
    }
}

fn rows(html: &str, table: &str) -> usize {
    let Some(at) = html.find(&format!("id=\"{table}\"")) else {
        return 0;
    };
    let end = html[at..].find("</table>").unwrap() + at;
    html[at..end].matches("<tr>").count() - 1
}

/// The cells after the row header that starts with `head` in the table with `class`.
fn cells(html: &str, class: &str, head: &str) -> Vec<String> {
    let at = html
        .find(&format!("class=\"report-table {class}\""))
        .unwrap();
    let table = &html[at..at + html[at..].find("</table>").unwrap()];
    let row = table
        .split("<tr>")
        .find(|r| r.starts_with(&format!("<th scope=\"row\">{head}")))
        .unwrap_or_else(|| panic!("no row {head} in {class}"));
    row.split("<td>")
        .skip(1)
        .map(|c| c[..c.find("</td>").unwrap()].to_owned())
        .collect()
}

/// Every drill-down link of the flow page with the number shown on it.
fn drill_links(html: &str) -> Vec<(String, i64)> {
    let mut out = Vec::new();
    for label in [">Now here (", ">Ever entered ("] {
        let mut from = 0;
        while let Some(i) = html[from..].find(label) {
            let at = from + i;
            let open = html[..at].rfind("<a href=\"").unwrap() + "<a href=\"".len();
            let href = html[open..at - 1].replace("&amp;", "&");
            let digits = &html[at + label.len()..];
            let n = digits[..digits.find(')').unwrap()].parse().unwrap();
            out.push((href, n));
            from = at + label.len();
        }
    }
    out
}

fn profile_links(html: &str, w: &[Uuid]) -> Vec<usize> {
    w.iter()
        .enumerate()
        .filter(|(_, id)| html.contains(&format!("Profile {id}")))
        .map(|(i, _)| i)
        .collect()
}

#[tokio::test]
async fn attribution_crm_pages_profiles_profile_tags_and_escaping() {
    let f = Fixture::new().await;
    let (status, html) = f.get(&format!("/crm/profiles?{}", f.scope())).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    assert_eq!(rows(&html, "crm-profiles"), 4);
    assert!(html.contains("Ann &lt;script&gt;") && !html.contains("Ann <script>"));
    assert!(html.contains("email: ann@example.com"));
    // Without a store the page uses the company's first store; the store selector
    // lists it, and the reports page links here.
    let (status, html) = f
        .get(&format!("/crm/profiles?company_id={}", f.company))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains(&format!("<option value=\"{}\" selected>", f.store)));
    let (_, reports) = f.get(&format!("/reports?company_id={}", f.company)).await;
    assert!(reports.contains(&format!("/crm/profiles?company_id={}", f.company)));
    // Filters: tag, identifier, segment; a segment combined with a tag is refused.
    let (_, html) = f
        .get(&format!("/crm/profiles?{}&tag=flow", f.scope()))
        .await;
    assert_eq!(rows(&html, "crm-profiles"), 2);
    let (_, html) = f
        .get(&format!(
            "/crm/profiles?{}&identifier=ann@example.com&identifier_kind=email",
            f.scope()
        ))
        .await;
    assert_eq!(rows(&html, "crm-profiles"), 1);
    let (_, html) = f
        .get(&format!(
            "/crm/profiles?{}&segment_id={}",
            f.scope(),
            f.segment
        ))
        .await;
    assert_eq!(rows(&html, "crm-profiles"), 2);
    let (status, html) = f
        .get(&format!(
            "/crm/profiles?{}&segment_id={}&tag=flow",
            f.scope(),
            f.segment
        ))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(html.contains("role=\"alert\""), "{html}");
    assert_eq!(rows(&html, "crm-profiles"), 0);
    // The profile page: attributes, tags with controls for a link manager, the
    // enrollment, and the timeline, all escaped.
    let path = format!("/crm/profiles/{}?{}", f.p[0], f.scope());
    let (status, html) = f.get(&path).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    assert!(html.contains("&lt;b&gt;gold&lt;/b&gt;") && !html.contains("<b>gold"));
    assert!(html.contains("&lt;i&gt;Hello&lt;/i&gt;") && !html.contains("<i>Hello"));
    assert!(html.contains("<strong>email.sent</strong>"));
    assert!(
        html.contains(&format!("/crm/campaigns/{}?", f.campaign)) && html.contains("<td>won</td>")
    );
    assert!(html.contains("class=\"crm-tag-add\""));
    assert!(html.contains(&format!("data-csrf=\"{}\"", f.w.c.f.csrf)));
    assert!(html.contains("aria-label=\"Remove tag flow\""));
    let (status, api) =
        f.w.user("GET", &format!("/v1/profiles/{}", f.p[0]), None)
            .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        html.contains("<title>Ann &lt;script&gt;</title>") && api["display_name"] == "Ann <script>"
    );
    for tag in api["tags"].as_array().unwrap() {
        assert!(html.contains(&format!("<li>{}", tag.as_str().unwrap())));
    }
    // A reader sees the tags without controls; the API refuses the write as well.
    f.w.c.f.upstream.mode.store(3, Ordering::Release);
    let (status, html) = f.get(&path).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("<li>flow</li>"));
    assert!(!html.contains("crm-tag-add") && !html.contains("crm-tag-remove"));
    let (status, _) =
        f.w.user("PUT", &format!("/v1/profiles/{}/tags/vip", f.p[0]), None)
            .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    f.w.c.f.upstream.mode.store(0, Ordering::Release);
    // Another store's profile is not shown under this store; no session is 401.
    let other = Uuid::parse_str(f.w.second_store().await["id"].as_str().unwrap()).unwrap();
    let foreign = f.seed.with_store(other).profile("person", json!({})).await;
    let (status, html) = f
        .get(&format!("/crm/profiles/{foreign}?{}", f.scope()))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(html.contains("role=\"alert\""));
    let r =
        f.w.c
            .f
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/crm/profiles?{}", f.scope()))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    // Activity types and segments: the count is on the segment's own page only.
    let (status, html) = f.get(&format!("/crm/activity-types?{}", f.scope())).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("<th scope=\"row\">email.sent</th>"));
    let (_, html) = f.get(&format!("/crm/segments?{}", f.scope())).await;
    assert!(html.contains("Flow &lt;seg&gt;") && !html.contains("crm-segment-count"));
    let (status, html) = f
        .get(&format!("/crm/segments/{}?{}", f.segment, f.scope()))
        .await;
    assert_eq!(status, StatusCode::OK, "{html}");
    assert!(html.contains("<strong id=\"crm-segment-count\">2</strong>"));
    let (_, api) =
        f.w.user("GET", &format!("/v1/segments/{}/count", f.segment), None)
            .await;
    assert_eq!(api["count"], 2);
    f.w.c.f.close().await;
}

#[tokio::test]
async fn attribution_crm_pages_campaign_flow_members_and_automation_link() {
    let f = Fixture::new().await;
    let path = format!("/crm/campaigns/{}?{}&{}", f.campaign, f.scope(), f.period());
    let (status, html) = f.get(&path).await;
    assert_eq!(status, StatusCode::OK, "{html}");
    // Current enrollments by stage, in the flow's order, plus no stage.
    for row in [
        "<th scope=\"row\">new</th><td>1</td>",
        "<th scope=\"row\">won (final)</th><td>1</td>",
        "<th scope=\"row\">stopped</th><td>1</td>",
        "<th scope=\"row\">(no stage)</th><td>1</td>",
    ] {
        assert!(html.contains(row), "{row}");
    }
    assert_eq!(rows(&html, "crm-stage-table"), 4);
    // Activity by variant: one email to one profile through the variant.
    assert!(html.contains("<th scope=\"row\">Ad</th><td>1</td><td>1</td><td>0</td><td>0</td>"));
    assert!(!html.contains("crm-automation"));
    let day = |d: chrono::DateTime<Utc>| format!("{}T00:00:00Z", d.date_naive());
    let window = format!(
        "start={}&end={}&timezone=UTC",
        day(f.start - Duration::days(1)),
        day(f.start + Duration::days(10))
    );
    let (status, api) =
        f.w.user(
            "GET",
            &format!(
                "/v1/activity-analytics?{window}&store_id={}&campaign_id={}&group_by=variant",
                f.store, f.campaign
            ),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{api}");
    assert_eq!(api["groups"].as_array().unwrap().len(), 1);
    assert_eq!(api["groups"][0]["group"], f.ad.to_string());
    assert_eq!(api["groups"][0]["activities"], 1);
    // The automation link: shown only while its origin is the configured one.
    let openbot = &f.w.c.f.setup.identity.config.openbot_origin;
    let link = openbot.join("ui/automations/42").unwrap().to_string();
    sqlx::query("UPDATE attribution_campaigns SET automation_link=$1 WHERE id=$2")
        .bind(&link)
        .bind(f.campaign)
        .execute(f.w.pool())
        .await
        .unwrap();
    let (_, html) = f.get(&path).await;
    assert!(html.contains(&format!("href=\"{link}\" rel=\"noreferrer\"")));
    sqlx::query("UPDATE attribution_campaigns SET automation_link='https://elsewhere.example/a' WHERE id=$1")
        .bind(f.campaign)
        .execute(f.w.pool())
        .await
        .unwrap();
    let (_, html) = f.get(&path).await;
    assert!(!html.contains("crm-automation") && !html.contains("elsewhere.example"));
    // The flow: stage boxes are a list; only the arrows are hidden, and the table
    // view repeats the figures.
    let (status, html) = f
        .get(&format!(
            "/crm/campaigns/{}/flow?{}&{}",
            f.campaign,
            f.scope(),
            f.period()
        ))
        .await;
    assert_eq!(status, StatusCode::OK, "{html}");
    assert!(html.contains("Cohort: <strong>4</strong>"));
    assert!(html.contains("<ol class=\"crm-stages\""));
    assert_eq!(
        html.matches("aria-hidden=\"true\"").count(),
        html.matches("class=\"crm-arrow\"").count()
    );
    for arrow in html.split("class=\"crm-arrow\"").skip(1) {
        let arrow = &arrow[..arrow.find("</li>").unwrap()];
        assert!(!arrow.contains("<a ") && !arrow.contains("<button"));
    }
    assert!(html.contains("crm-flow-stages") && html.contains("crm-flow-moves"));
    assert!(html.contains("Now here (1)") && html.contains("Ever entered (3)"));
    let (status, api) =
        f.w.user(
            "GET",
            &format!("/v1/campaigns/{}/flow?{window}", f.campaign),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{api}");
    assert_eq!(api["cohort"], 4);
    let stages = api["stages"].as_array().unwrap();
    assert_eq!(html.matches("<li class=\"crm-stage").count(), stages.len());
    let days = |v: &Value| v.as_f64().map_or("–".to_owned(), |d| format!("{d:.1}"));
    for st in stages {
        let row = cells(&html, "crm-flow-stages", st["stage"].as_str().unwrap());
        assert_eq!(
            row,
            vec![
                st["entered"].to_string(),
                st["now"].to_string(),
                days(&st["median_days_ended"]),
                days(&st["median_days_waiting"]),
            ],
            "{st}"
        );
    }
    let moves = api["moves"].as_array().unwrap();
    assert!(!moves.is_empty());
    for m in moves {
        assert!(html.contains(&format!(
            "<tr><td>{}</td><td>{}</td><td>{}</td>",
            m["from"].as_str().unwrap(),
            m["to"].as_str().unwrap(),
            m["enrollments"]
        )));
    }
    // Each box's two lists hold exactly its numbers, `stopped` included.
    let links = drill_links(&html);
    assert_eq!(links.len(), 2 * stages.len());
    assert!(links.iter().any(|(href, _)| href.contains("stage=stopped")));
    for (href, n) in links {
        let (status, list) = f.get(&href).await;
        assert_eq!(status, StatusCode::OK, "{href}");
        assert_eq!(rows(&list, "crm-members") as i64, n, "{href}");
    }
    // Drill-downs: now and ever for every stage, `stopped` included.
    let (status, html) = f.members("new", "now", "").await;
    assert_eq!(status, StatusCode::OK, "{html}");
    assert_eq!(profile_links(&html, &f.p), vec![1]);
    let (_, html) = f.members("new", "ever", "").await;
    assert_eq!(profile_links(&html, &f.p), vec![0, 1, 2]);
    let (_, html) = f.members("stopped", "now", "").await;
    assert_eq!(profile_links(&html, &f.p), vec![2]);
    let (_, html) = f.members("stopped", "ever", "").await;
    assert_eq!(profile_links(&html, &f.p), vec![2]);
    let (_, html) = f
        .members("new", "ever", &format!("&segment_id={}", f.segment))
        .await;
    assert_eq!(profile_links(&html, &f.p), vec![0, 2]);
    let (_, html) = f
        .members("new", "ever", &format!("&ad_id={}", Uuid::new_v4()))
        .await;
    assert!(
        html.contains("role=\"alert\""),
        "an unknown variant is refused"
    );
    let (status, html) = f.members("New", "now", "").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(html.contains("stage_invalid"));
    // Paging: 50 per page, newest entry first, a sealed cursor bound to the filter.
    for i in 0..50 {
        let p = f.seed.profile("person", json!({})).await;
        let e = f
            .seed
            .enroll(
                f.campaign,
                p,
                Some(f.ad),
                f.start + Duration::minutes(i + 1),
            )
            .await;
        f.seed.move_to(e, "new", f.start + Duration::days(1)).await;
    }
    let (_, first) = f.members("new", "now", "").await;
    assert_eq!(rows(&first, "crm-members"), 50);
    assert!(
        profile_links(&first, &f.p).is_empty(),
        "P1 entered first, so it is last"
    );
    let cursor = next(&first).expect("a next page");
    let (status, second) = f.members("new", "now", &format!("&cursor={cursor}")).await;
    assert_eq!(status, StatusCode::OK, "{second}");
    assert_eq!(profile_links(&second, &f.p), vec![1]);
    assert!(next(&second).is_none());
    let (status, html) = f.members("new", "ever", &format!("&cursor={cursor}")).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "a cursor is bound to its list"
    );
    assert!(html.contains("cursor_invalid"));
    f.w.c.f.close().await;
}

#[tokio::test]
async fn attribution_crm_pages_failed_read_is_a_whole_page_error() {
    let f = Fixture::new().await;
    let path = format!("/crm/campaigns/{}?{}", f.campaign, f.scope());
    let mut blocker = f.w.pool().begin().await.unwrap();
    sqlx::query("LOCK TABLE attribution_enrollments IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();
    let (status, html) = f.get(&path).await;
    blocker.rollback().await.unwrap();
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{html}");
    assert!(html.contains("role=\"alert\"") && html.contains("query_timeout"));
    assert!(!html.contains("crm-stage-table") && !html.contains("Activity by variant"));
    let (status, _) = f.get(&path).await;
    assert_eq!(status, StatusCode::OK);
    f.w.c.f.close().await;
}

#[tokio::test]
async fn attribution_crm_pages_every_page_renders_for_a_reader_and_not_for_a_foreign_company() {
    let f = Fixture::new().await;
    let pages = [
        format!("/crm/profiles?{}", f.scope()),
        format!("/crm/profiles/{}?{}", f.p[0], f.scope()),
        format!("/crm/activity-types?{}", f.scope()),
        format!("/crm/segments?{}", f.scope()),
        format!("/crm/segments/{}?{}", f.segment, f.scope()),
        format!("/crm/campaigns/{}?{}", f.campaign, f.scope()),
        format!("/crm/campaigns/{}/flow?{}", f.campaign, f.scope()),
        format!(
            "/crm/campaigns/{}/flow/members?{}&stage=new&mode=ever",
            f.campaign,
            f.scope()
        ),
    ];
    f.w.c.f.upstream.mode.store(3, Ordering::Release);
    for path in &pages {
        let (status, html) = f.get(path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {html}");
        assert!(!html.contains("role=\"alert\""), "{path}");
    }
    f.w.c.f.upstream.mode.store(0, Ordering::Release);
    // Another company: the identity service refuses it, and nothing of this company
    // reaches the page.
    let foreign = Uuid::new_v4();
    for path in &pages {
        let path = path.replace(&f.company.to_string(), &foreign.to_string());
        let (status, html) = f.get(&path).await;
        assert!(status.is_client_error(), "{path}: {status}");
        assert!(html.contains("role=\"alert\""), "{path}");
        assert!(!html.contains("Ann &lt;script&gt;") && !html.contains("email.sent"));
    }
    // A store of this company that does not hold the record.
    let other = f.w.second_store().await["id"].as_str().unwrap().to_owned();
    for path in &pages[1..] {
        if path.contains("/crm/segments?") || path.contains("activity-types") {
            continue;
        }
        let path = path.replace(&f.store.to_string(), &other);
        let (status, html) = f.get(&path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {html}");
        assert!(html.contains("role=\"alert\""));
    }
    f.w.c.f.close().await;
}
