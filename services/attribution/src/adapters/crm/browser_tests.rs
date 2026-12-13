//! The customer-record pages in Chromium (plan 05C, gate B2 H4).
use super::crm_tests::Crm;
use super::pages_tests::Fixture as Pages;
use super::*;
use axum::{extract::Path, routing::post};
use serde_json::json;

#[tokio::test]
#[ignore = "Requires pinned Playwright Chromium; CI and final gate run explicitly"]
async fn attribution_profiles_browser_pages_tags_flow_and_drill_down() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let c = Catalog::with_fixture(Fixture::with_origin(&origin).await).await;
    let key = Crm::issue(&c, &c.store["id"], &["profiles:read", "profiles:write"]).await;
    let f = Pages::on(Crm { c, key }).await;
    // Script-bearing text where the schema allows free text: an attribute value, a
    // segment name, a property. Tags and stages are tokens by constraint.
    sqlx::query("UPDATE attribution_profiles SET attributes='{\"note\":\"<img src=x onerror=\\\"window.injected=true\\\">\"}' WHERE id=$1")
        .bind(f.p[1]).execute(f.w.pool()).await.unwrap();
    sqlx::query(
        "UPDATE attribution_segments SET name='<script>window.injected=true</script>' WHERE id=$1",
    )
    .bind(f.segment)
    .execute(f.w.pool())
    .await
    .unwrap();
    let foreign = f.seed.foreign().await;
    foreign.profile("person", json!({})).await;
    let modes = f.w.c.f.upstream.mode.clone();
    let app = f.w.c.f.app.clone().route(
        "/fixture/role/{mode}",
        post(move |Path(mode): Path<u8>| {
            let modes = modes.clone();
            async move {
                modes.store(mode, Ordering::Release);
                StatusCode::NO_CONTENT
            }
        }),
    );
    let shutdown = CancellationToken::new();
    let stop = shutdown.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(stop.cancelled_owned())
            .await
    });
    let output = tokio::time::timeout(
        Duration::from_secs(90),
        tokio::process::Command::new("node")
            .arg("browser/profiles.mjs")
            .env("ATTRIBUTION_BROWSER_ORIGIN", &origin)
            .env("ATTRIBUTION_BROWSER_SESSION", &f.w.c.f.token.0)
            .env("ATTRIBUTION_BROWSER_COMPANY", f.company.to_string())
            .env("ATTRIBUTION_BROWSER_STORE", f.store.to_string())
            .env("ATTRIBUTION_BROWSER_CAMPAIGN", f.campaign.to_string())
            .env("ATTRIBUTION_BROWSER_PROFILE", f.p[1].to_string())
            .env("ATTRIBUTION_BROWSER_FOREIGN", foreign.company.to_string())
            .env(
                "ATTRIBUTION_BROWSER_OPENBOT",
                f.w.c.f.setup.identity.config.openbot_origin.as_str(),
            )
            .env(
                "ATTRIBUTION_BROWSER_START",
                (f.start - chrono::Duration::days(1))
                    .date_naive()
                    .to_string(),
            )
            .env(
                "ATTRIBUTION_BROWSER_END",
                (f.start + chrono::Duration::days(10))
                    .date_naive()
                    .to_string(),
            )
            .kill_on_drop(true)
            .output(),
    )
    .await;
    shutdown.cancel();
    server.await.unwrap().unwrap();
    // The tag the journey added and removed through the page is gone, and the one it
    // added and kept is stored.
    let tags: Vec<String> = sqlx::query_scalar(
        "SELECT tag FROM attribution_profile_tags WHERE profile_id=$1 ORDER BY tag",
    )
    .bind(f.p[1])
    .fetch_all(f.w.pool())
    .await
    .unwrap();
    let link: Option<String> =
        sqlx::query_scalar("SELECT automation_link FROM attribution_campaigns WHERE id=$1")
            .bind(f.campaign)
            .fetch_one(f.w.pool())
            .await
            .unwrap();
    f.w.c.f.close().await;
    let output = output.expect("browser deadline").expect("node available");
    println!("{}", String::from_utf8_lossy(&output.stdout));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(tags, vec!["kept".to_owned()]);
    assert_eq!(link, None, "the refused link was not stored");
}
