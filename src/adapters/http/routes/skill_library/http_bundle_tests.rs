use super::*;
use axum::body::Bytes;

const CONTENT_TYPE: &str = "multipart/form-data; boundary=skill-boundary";

#[tokio::test]
async fn restricted_skill_zip_export_is_refused_to_the_owner() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (app, authority) = app(&f).await;
    let owner = cookie(&f, &authority, f.owner).await;
    let mut input = payload("restricted-zip");
    input["access_level"] = json!(6);
    let created = app
        .clone()
        .oneshot(request(
            "POST",
            &format!("/api/companies/{}/skills", f.company),
            &owner,
            serde_json::to_vec(&input).unwrap(),
            "application/json",
        ))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let skill: Skill = serde_json::from_value(value(created).await).unwrap();
    let download = app
        .oneshot(request(
            "GET",
            &format!("/ui/companies/{}/skills/{}/bundle", f.company, skill.id),
            &owner,
            vec![],
            "application/json",
        ))
        .await
        .unwrap();
    assert_eq!(download.status(), StatusCode::FORBIDDEN);
    assert!(!download.headers().contains_key(header::CONTENT_DISPOSITION));
}

async fn source(app: &Router, owner: &HeaderValue) -> (Skill, Bytes) {
    let mut input = payload("script-directory");
    let asset = SkillFile::from_bytes(
        "scripts/check.py".into(),
        b"#!/usr/bin/env python3\nprint('bundle')\n",
        true,
    )
    .unwrap();
    input["files"] = json!([asset]);
    let created = app
        .clone()
        .oneshot(request(
            "POST",
            "/api/skill-library",
            owner,
            serde_json::to_vec(&input).unwrap(),
            "application/json",
        ))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let source: Skill = serde_json::from_value(value(created).await).unwrap();
    let downloaded = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/ui/skill-library/{}/bundle", source.id),
            owner,
            vec![],
            "application/json",
        ))
        .await
        .unwrap();
    assert_eq!(downloaded.status(), StatusCode::OK);
    assert_eq!(
        downloaded.headers()[header::CONTENT_TYPE],
        "application/zip"
    );
    assert_eq!(
        downloaded.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    let archive = to_bytes(downloaded.into_body(), archive::MAX_ARCHIVE_BYTES)
        .await
        .unwrap();
    (source, archive)
}

async fn import(app: &Router, f: &Fixture, owner: &HeaderValue, archive: &[u8]) -> Uuid {
    let response = app
        .clone()
        .oneshot(request(
            "POST",
            &format!("/ui/companies/{}/skills/import", f.company),
            owner,
            multipart(archive),
            CONTENT_TYPE,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("Skill directory imported."));
    sqlx::query_scalar("SELECT id FROM skills WHERE company_id=$1 AND slug='script-directory'")
        .bind(f.company)
        .fetch_one(&f.database.pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn skill_bundle_http_import_download_replace_and_asset_metadata() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (app, authority) = app(&f).await;
    let owner = cookie(&f, &authority, f.owner).await;
    let (source, archive) = source(&app, &owner).await;
    let id = import(&app, &f, &owner, &archive).await;
    let company_uri = format!("/ui/companies/{}/skills/{id}/bundle", f.company);
    let files = app
        .clone()
        .oneshot(request(
            "GET",
            &(company_uri.clone() + "/files"),
            &owner,
            vec![],
            "application/json",
        ))
        .await
        .unwrap();
    assert_eq!(files.status(), StatusCode::OK);
    let html = String::from_utf8(
        to_bytes(files.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(html.contains("scripts/check.py") && html.contains("executable"));
    let mut replacement = source.clone();
    replacement.files = vec![
        SkillFile::from_bytes("scripts/check.py".into(), b"print('replacement')\n", false).unwrap(),
    ];
    let data = archive::encode(&replacement).unwrap();
    let current_rev: Uuid =
        sqlx::query_scalar("SELECT current_revision_id FROM skills WHERE company_id=$1 AND id=$2")
            .bind(f.company)
            .bind(id)
            .fetch_one(&f.database.pool)
            .await
            .unwrap();
    for (uri, expected) in [
        (company_uri, current_rev),
        (
            format!("/ui/skill-library/{}/bundle", source.id),
            source.current_revision_id,
        ),
    ] {
        let mut body = format!(
            "--skill-boundary\r\nContent-Disposition: form-data; name=\"expected_revision_id\"\r\n\r\n{expected}\r\n"
        ).into_bytes();
        body.extend_from_slice(&multipart(&data));
        let response = app
            .clone()
            .oneshot(request("POST", &uri, &owner, body.clone(), CONTENT_TYPE))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let replay = app
            .clone()
            .oneshot(request("POST", &uri, &owner, body, CONTENT_TYPE))
            .await
            .unwrap();
        let replay = to_bytes(replay.into_body(), 1024 * 1024).await.unwrap();
        assert!(String::from_utf8_lossy(&replay).contains("modified concurrently"));
        let downloaded = app
            .clone()
            .oneshot(request("GET", &uri, &owner, vec![], "application/json"))
            .await
            .unwrap();
        assert_eq!(downloaded.status(), StatusCode::OK);
        let data = to_bytes(downloaded.into_body(), archive::MAX_ARCHIVE_BYTES)
            .await
            .unwrap();
        assert_eq!(
            archive::decode(&data).unwrap().files,
            Some(replacement.files.clone())
        );
    }
}

async fn assert_stranger_denied(
    app: &Router,
    stranger: &HeaderValue,
    company_uri: &str,
    library_uri: &str,
    import_uri: &str,
) {
    // Both tenant membership and the operator workspace hide their existence from strangers.
    for uri in [company_uri, library_uri] {
        for suffix in ["", "/files"] {
            assert_eq!(
                app.clone()
                    .oneshot(request(
                        "GET",
                        &(uri.to_owned() + suffix),
                        stranger,
                        vec![],
                        "application/json"
                    ))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::NOT_FOUND
            );
        }
        assert_eq!(
            app.clone()
                .oneshot(request(
                    "POST",
                    uri,
                    stranger,
                    multipart(b"invalid ZIP"),
                    CONTENT_TYPE
                ))
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        app.clone()
            .oneshot(request(
                "POST",
                import_uri,
                stranger,
                multipart(b"invalid ZIP"),
                CONTENT_TYPE
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn skill_bundle_http_tenant_operator_and_csrf_guards() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (app, authority) = app(&f).await;
    let owner = cookie(&f, &authority, f.owner).await;
    let stranger = cookie(&f, &authority, f.stranger).await;
    let (source, archive) = source(&app, &owner).await;
    let id = import(&app, &f, &owner, &archive).await;
    let import_uri = format!("/ui/companies/{}/skills/import", f.company);
    let company_uri = format!("/ui/companies/{}/skills/{id}/bundle", f.company);
    let library_uri = format!("/ui/skill-library/{}/bundle", source.id);
    assert_stranger_denied(&app, &stranger, &company_uri, &library_uri, &import_uri).await;
    let foreign_uri = format!("/ui/companies/{}/skills/{id}/bundle", f.foreign);
    assert_eq!(
        app.clone()
            .oneshot(request(
                "GET",
                &foreign_uri,
                &owner,
                vec![],
                "application/json"
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let mut csrf = request(
        "POST",
        &import_uri,
        &owner,
        multipart(&archive),
        CONTENT_TYPE,
    );
    csrf.headers_mut()
        .insert(header::ORIGIN, "https://foreign.example".parse().unwrap());
    assert_eq!(
        app.oneshot(csrf).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn skill_bundle_http_members_cannot_upload_and_root_admins_manage_root_skills() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (app, authority) = app(&f).await;
    let owner = cookie(&f, &authority, f.owner).await;
    let (_, archive) = source(&app, &owner).await;
    let id = import(&app, &f, &owner, &archive).await;
    let uri = format!("/ui/companies/{}/skills/{id}/bundle", f.company);
    // Refusals tell nothing (Plan06 02A.4). A root skill is configured by whoever manages the root
    // (Plan07 user decision a): a root admin reads and imports it, a member does neither.
    for (actor, status) in [(f.member, StatusCode::NOT_FOUND), (f.admin, StatusCode::OK)] {
        let actor = cookie(&f, &authority, actor).await;
        for suffix in ["", "/files"] {
            assert_eq!(
                app.clone()
                    .oneshot(request(
                        "GET",
                        &(uri.clone() + suffix),
                        &actor,
                        vec![],
                        "application/json"
                    ))
                    .await
                    .unwrap()
                    .status(),
                status
            );
        }
        for destination in [&uri, &format!("/ui/companies/{}/skills/import", f.company)] {
            assert_eq!(
                app.clone()
                    .oneshot(request(
                        "POST",
                        destination,
                        &actor,
                        multipart(b"invalid ZIP"),
                        CONTENT_TYPE
                    ))
                    .await
                    .unwrap()
                    .status(),
                status,
                "a malformed upload is refused on the form for a root manager only"
            );
        }
    }
}

#[tokio::test]
async fn skill_bundle_http_failed_replacement_keeps_original_bytes_and_modes() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (app, authority) = app(&f).await;
    let owner = cookie(&f, &authority, f.owner).await;
    let (source, archive) = source(&app, &owner).await;
    let id = import(&app, &f, &owner, &archive).await;
    for uri in [
        format!("/ui/companies/{}/skills/{id}/bundle", f.company),
        format!("/ui/skill-library/{}/bundle", source.id),
    ] {
        let failed = app
            .clone()
            .oneshot(request(
                "POST",
                &uri,
                &owner,
                multipart(b"invalid ZIP"),
                CONTENT_TYPE,
            ))
            .await
            .unwrap();
        assert_eq!(failed.status(), StatusCode::OK);
        let html = String::from_utf8(
            to_bytes(failed.into_body(), 1024 * 1024)
                .await
                .unwrap()
                .to_vec(),
        )
        .unwrap();
        assert!(html.contains("Invalid skill ZIP"));
        let restored = app
            .clone()
            .oneshot(request("GET", &uri, &owner, vec![], "application/json"))
            .await
            .unwrap();
        let after = to_bytes(restored.into_body(), archive::MAX_ARCHIVE_BYTES)
            .await
            .unwrap();
        let imported = archive::decode(&after).unwrap();
        assert_eq!(imported.files, Some(source.files.clone()));
        assert_eq!(imported.instructions, source.instructions);
    }
}
