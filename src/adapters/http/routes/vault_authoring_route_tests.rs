use super::*;

async fn html(f: &Fixture, path: &str, cookie: &str) -> (StatusCode, String) {
    let mut request = f.request("GET", path, String::new(), None);
    request
        .headers_mut()
        .insert("cookie", cookie.parse().unwrap());
    let response = f.app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 200_000).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn vault_authoring_picker_is_owner_scoped_and_only_exposes_approved_metadata() {
    let f = Fixture::new().await;
    let config = Arc::new(AppConfig::for_test());
    let other = browser_identity(&f.p, &config).await;
    crate::adapters::persistence::test_support::insert_root_member(
        f.p.pool(),
        crate::domain::workflow::CompanyId::new(f.company),
        other.user,
        crate::entities::company_member::CompanyAccessRole::Admin,
        crate::entities::access_level::AccessLevel::PUBLIC,
    )
    .await;
    let mut tx = f.p.pool().begin().await.unwrap();
    crate::adapters::persistence::participant::create_person_principal_on(
        &mut tx,
        f.company,
        other.user,
        "other-administrator",
        "other-administrator@example.test",
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let source = format!(
        "/ui/companies/{}/connection-credentials/http/{}",
        f.company, f.connection
    );
    let (status, before) = html(&f, &source, &other.cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert!(before.contains("static-api-key") && before.contains("static-bearer"));
    assert!(
        !before.contains("&lt;private label&gt;") && !before.contains("sentinel-never-in-browser")
    );
    let (status, consent) = html(&f, &f.path(), &f.cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert!(consent.contains("&lt;private label&gt;") && consent.contains("hx-sync=\"this:drop\""));
    assert!(!consent.contains("sentinel-never-in-browser"));
    let directory =
        std::env::var_os("VAULT_AUTHORING_BROWSER_FIXTURES").map(std::path::PathBuf::from);
    if let Some(directory) = &directory {
        std::fs::create_dir_all(directory).unwrap();
        let (_, source) = html(&f, &source, &f.cookie).await;
        std::fs::write(directory.join("source.html"), source).unwrap();
        std::fs::write(directory.join("consent.html"), &consent).unwrap();
        crate::adapters::http::routes::ui_integrations::tests::google_tests::emit_google_fixtures(
            directory,
        )
        .await;
        std::fs::write(
            directory.join("app.js"),
            crate::adapters::http::pages::application_javascript(),
        )
        .unwrap();
        std::fs::write(
            directory.join("theme-init.js"),
            crate::adapters::http::pages::theme_init_javascript(),
        )
        .unwrap();
    }
    let (status, denied) = html(&f, &f.path(), &other.cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!denied.contains("private label"));
    assert!(!denied.contains(&f.account.id.as_uuid().to_string()));
    let mut request = f.request(
        "POST",
        &f.path(),
        format!("account_revision={}%3A1", f.account.id.as_uuid()),
        Some("http://localhost:3000"),
    );
    request
        .headers_mut()
        .insert("HX-Request", "true".parse().unwrap());
    let response = f.app.clone().oneshot(request).await.unwrap();
    let account_path = format!("/ui/profile/vault/{}", f.account.id.as_uuid());
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["HX-Redirect"], account_path);
    assert!(!response.headers().contains_key("Location"));
    let (status, account) = html(&f, &account_path, &f.cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert!(account.contains("Owner consent recorded") && account.contains("Unbind connection"));
    assert!(!account.contains("id=\"vault-binding-consent\""));
    if let Some(directory) = &directory {
        let headers: std::collections::BTreeMap<_, _> = ["location", "hx-redirect"]
            .into_iter()
            .filter_map(|name| Some((name, response.headers().get(name)?.to_str().unwrap())))
            .collect();
        let reply = serde_json::json!({"status": response.status().as_u16(), "headers": headers, "target": account_path});
        std::fs::write(
            directory.join("generic-confirmation.json"),
            reply.to_string(),
        )
        .unwrap();
        std::fs::write(directory.join("generic-owner-account.html"), account).unwrap();
    }
    let (status, configured) = html(&f, &source, &other.cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        configured.contains("&lt;private label&gt;")
            && configured.contains("Owner consent recorded.")
    );
    assert!(!configured.contains("sentinel-never-in-browser"));
    sqlx::query("UPDATE principals SET kind='external', user_id=NULL, updated_at=clock_timestamp() WHERE company_id=$1 AND user_id=$2")
        .bind(f.company)
        .bind(other.user)
        .execute(f.p.pool())
        .await
        .unwrap();
    assert_ne!(html(&f, &source, &other.cookie).await.0, StatusCode::OK);
}

#[tokio::test]
async fn vault_authoring_foreign_company_cannot_inspect_a_connection_source() {
    let f = Fixture::new().await;
    let other = browser_identity(&f.p, &Arc::new(AppConfig::for_test())).await;
    let path = format!(
        "/ui/companies/{}/connection-credentials/http/{}",
        other.company, f.connection
    );
    let (status, body) = html(&f, &path, &f.cookie).await;
    assert_ne!(status, StatusCode::OK);
    assert!(!body.contains("private label") && !body.contains("sentinel-never-in-browser"));
}
