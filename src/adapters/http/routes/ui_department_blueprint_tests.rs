//! `blueprint_ui_` (plan 10, 06A): the department page's Blueprint card and panels over the real
//! use cases and database. The card and every panel answer the unit's managers only; a preview
//! applies through the same digest and key the JSON route takes; a stale apply re-renders the
//! current plan; history records who applied it.
use axum::{body::Body, extract::FromRequest, http::Request};

use super::super::super::authorization_test_support::{Fixture, denied};
use super::super::tests::{body, create, person, workspace};
use super::*;
use axum::http::StatusCode;

const BOUNDARY: &str = "----blueprint";

async fn multipart(fields: &[(&str, Option<&str>, &[u8])]) -> Multipart {
    let mut body: Vec<u8> = Vec::new();
    for (name, filename, content) in fields {
        body.extend(format!("--{BOUNDARY}\r\n").as_bytes());
        let disposition = match filename {
            Some(filename) => format!(
                "Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
            ),
            None => format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n"),
        };
        body.extend(disposition.as_bytes());
        body.extend(*content);
        body.extend(b"\r\n");
    }
    body.extend(format!("--{BOUNDARY}--\r\n").as_bytes());
    let request = Request::builder()
        .method("POST")
        .header(
            "content-type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(Body::from(body))
        .unwrap();
    Multipart::from_request(request, &()).await.unwrap()
}

async fn previewed(
    f: &Fixture,
    user: &crate::entities::user::User,
    unit: DepartmentId,
    fields: &[(&str, Option<&str>, &[u8])],
) -> AppResult<String> {
    preview(
        workspace(f, user),
        Path((f.company.id, unit.as_uuid())),
        multipart(fields).await,
    )
    .await
    .map(|html| html.0)
}

/// The value of the apply form's hidden `name` input.
fn hidden(html: &str, name: &str) -> String {
    let marker = format!(r#"name="{name}" value=""#);
    let at = html
        .find(&marker)
        .unwrap_or_else(|| panic!("no {name} in {html}"))
        + marker.len();
    html[at..at + html[at..].find('"').unwrap()].to_owned()
}

/// The apply form as the browser posts it.
fn apply_form(
    document: &str,
    plan_digest: String,
    key: &str,
    previewed: &str,
) -> axum::extract::Request {
    let body = serde_urlencoded::to_string([
        ("document", document),
        ("encoding", "yaml"),
        ("plan_digest", &plan_digest),
        ("key", key),
        ("previewed", previewed),
    ])
    .unwrap();
    Request::builder()
        .method("POST")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from(body))
        .unwrap()
}

/// 06A.1: a member who does not manage the unit sees no card and gets the stranger's `404` from
/// every panel; the owner sees the card, its two warnings, and the export with its download.
#[tokio::test]
async fn blueprint_ui_card_and_panels_answer_managers_only() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let unit = create(&f, "Ops", "ops").await;
    let member = person(&f, &f.member).await;
    f.departments()
        .add_member(f.owner.id, f.company.id, unit, PrincipalId::new(member))
        .await
        .unwrap();
    let path = || Path((f.company.id, unit.as_uuid()));

    let shown = show_department(workspace(&f, &f.member), path())
        .await
        .unwrap()
        .0;
    assert!(shown.contains("ops@") && !shown.contains("department-blueprint"));
    let hidden_from_member = [
        denied(
            export_panel(workspace(&f, &f.member), path()).await,
            StatusCode::NOT_FOUND,
            "Ops",
        )
        .await,
        denied(
            download(workspace(&f, &f.member), path()).await,
            StatusCode::NOT_FOUND,
            "Ops",
        )
        .await,
        denied(
            history_panel(workspace(&f, &f.member), path()).await,
            StatusCode::NOT_FOUND,
            "Ops",
        )
        .await,
        denied(
            import_panel(
                workspace(&f, &f.member),
                path(),
                Query(ImportQuery::default()),
            )
            .await,
            StatusCode::NOT_FOUND,
            "Ops",
        )
        .await,
        denied(
            previewed(&f, &f.member, unit, &[("document", None, b"version: 1\n")]).await,
            StatusCode::NOT_FOUND,
            "Ops",
        )
        .await,
        denied(
            apply(
                workspace(&f, &f.member),
                path(),
                apply_form("version: 1\n", "a".repeat(64), "k", ""),
            )
            .await,
            StatusCode::NOT_FOUND,
            "Ops",
        )
        .await,
    ];
    assert_eq!(hidden_from_member.len(), 6);
    // 10B-P06-B1-R1-F2: the check comes before the body is read, so an oversized upload from a
    // member is the stranger's `404`, not the document bound.
    let over = vec![b'#'; crate::application::blueprint::parse::MAX_DOCUMENT_BYTES + 1];
    denied(
        previewed(&f, &f.member, unit, &[("file", Some("big.yaml"), &over)]).await,
        StatusCode::NOT_FOUND,
        "Ops",
    )
    .await;

    let shown = show_department(workspace(&f, &f.owner), path())
        .await
        .unwrap()
        .0;
    assert!(shown.contains(r#"id="department-blueprint""#));
    assert!(shown.contains("An export is the setup, not a backup"));
    assert!(shown.contains("gives its agents the prompts and tool grants written in it"));
    assert!(
        !shown.contains("blueprint-export-text"),
        "the panels load on demand"
    );
    let export = export_panel(workspace(&f, &f.owner), path())
        .await
        .unwrap()
        .0;
    assert!(export.contains(r#"id="blueprint-export-text""#) && export.contains("slug: ops"));
    let response = download(workspace(&f, &f.owner), path()).await.unwrap();
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        HeaderValue::from_static("application/yaml")
    );
    let (status, _, yaml) = body(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(yaml.contains("slug: ops"));

    // 06B.3: the samples are offered and a picked one fills the form with its seats.
    let import = import_panel(
        workspace(&f, &f.owner),
        path(),
        Query(ImportQuery {
            sample: "goals-office".into(),
        }),
    )
    .await
    .unwrap()
    .0;
    assert!(import.contains(r#"<option value="goals-office" selected>"#));
    assert!(import.contains("A sample names no person"));
    assert!(import.contains("goals-planner"));
}

/// 06A.3–06A.5: an over-bound document is refused before it is parsed, a hostile one shows as
/// text; a previewed plan applies with its digest and key and redraws the section; an apply
/// whose unit changed after the preview re-renders the current plan and says so; history names
/// the person.
#[tokio::test]
async fn blueprint_ui_preview_apply_stale_and_history() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let unit = create(&f, "Ops", "ops").await;
    let path = || Path((f.company.id, unit.as_uuid()));

    let over = vec![b'#'; crate::application::blueprint::parse::MAX_DOCUMENT_BYTES + 1];
    let html = previewed(&f, &f.owner, unit, &[("file", Some("big.yaml"), &over)])
        .await
        .unwrap();
    assert!(html.contains(r#"id="blueprint-import-error""#) && html.contains("at most 262144"));
    let html = previewed(&f, &f.owner, unit, &[("document", None, b"  \n")])
        .await
        .unwrap();
    assert!(html.contains("Paste a document or choose a file"));

    let (yaml, _) = blueprints_of(&f)
        .export_for_page(f.owner.id, f.company.id, unit)
        .await
        .unwrap();
    assert!(yaml.contains("name: Ops\n"), "{yaml}");
    let hostile = yaml.replace(
        "name: Ops\n",
        concat!("name: \"", "<script>", "alert(1)</script>\"\n"),
    );
    let html = previewed(
        &f,
        &f.owner,
        unit,
        &[("document", None, hostile.as_bytes())],
    )
    .await
    .unwrap();
    assert!(
        !html.contains("<script>") && html.contains("&lt;script&gt;"),
        "{html}"
    );
    let html = previewed(&f, &f.owner, unit, &[("document", None, b"version: [1\n")])
        .await
        .unwrap();
    assert!(html.contains(r#"id="blueprint-import-error""#) && html.contains("version: [1"));

    // Pasted with the CRLF line breaks a browser submits.
    let renamed = yaml.replace("name: Ops\n", "name: Operations\n");
    let html = previewed(
        &f,
        &f.owner,
        unit,
        &[("document", None, renamed.replace('\n', "\r\n").as_bytes())],
    )
    .await
    .unwrap();
    assert!(html.contains(r#"data-op="update_unit""#), "{html}");
    let (digest, key, lines) = (
        hidden(&html, "plan_digest"),
        hidden(&html, "key"),
        "ops · update_unit\n",
    );

    // The unit changes after the preview: nothing is applied and the current plan is shown.
    f.departments()
        .update_department(
            f.owner.id,
            f.company.id,
            unit,
            DepartmentEdit {
                name: Some("Other".into()),
                ..DepartmentEdit::default()
            },
        )
        .await
        .unwrap();
    let response = apply(
        workspace(&f, &f.owner),
        path(),
        apply_form(&renamed, digest.clone(), &key, lines),
    )
    .await
    .unwrap();
    assert!(response.headers().get("HX-Retarget").is_none());
    let (_, _, html) = body(response).await;
    assert!(html.contains(r#"id="blueprint-stale""#), "{html}");
    assert!(html.contains("Other → Operations"), "{html}");
    let fresh = hidden(&html, "plan_digest");
    let stale_ops: Vec<String> = html
        .match_indices(r#"data-op=""#)
        .map(|(at, marker)| {
            let rest = &html[at + marker.len()..];
            rest[..rest.find('"').unwrap()].to_owned()
        })
        .collect();
    assert_ne!(fresh, digest);
    assert_ne!(hidden(&html, "key"), key);
    assert!(
        blueprints_of(&f)
            .history(f.owner.id, f.company.id, unit)
            .await
            .unwrap()
            .is_empty()
    );

    let fresh_key = hidden(&html, "key");
    let replay = apply_form(&renamed, fresh.clone(), &fresh_key, lines);
    let response = apply(
        workspace(&f, &f.owner),
        path(),
        apply_form(&renamed, fresh, &fresh_key, lines),
    )
    .await
    .unwrap();
    assert_eq!(response.headers()["HX-Retarget"], "#department-section");
    assert_eq!(response.headers()["HX-Reswap"], "outerHTML");
    let (status, pushed, html) = body(response).await;
    assert_eq!(status, StatusCode::OK);
    assert!(pushed.is_some_and(|url| url.contains(&unit.to_string())));
    let ops: Vec<&str> = stale_ops.iter().map(String::as_str).collect();
    assert!(
        html.contains(&format!("Applied the blueprint: {} operation", ops.len())),
        "{ops:?} {html}"
    );
    assert!(html.contains(">Operations<"));

    let history = history_panel(workspace(&f, &f.owner), path())
        .await
        .unwrap()
        .0;
    assert!(history.contains(r#"data-origin="person""#), "{history}");
    assert!(history.contains("update_unit ×1"));

    // A second submit of the same form replays the first apply and says so.
    let response = apply(workspace(&f, &f.owner), path(), replay)
        .await
        .unwrap();
    let (_, _, html) = body(response).await;
    assert!(html.contains("This preview was already applied"), "{html}");
    assert_eq!(
        blueprints_of(&f)
            .history(f.owner.id, f.company.id, unit)
            .await
            .unwrap()
            .len(),
        1
    );
}

fn blueprints_of(f: &Fixture) -> Arc<crate::application::blueprint::BlueprintUseCases> {
    super::super::tests::blueprints(f)
}

/// `src/adapters/http/AGENTS.md`: another company's valid unit id under the owner's own company
/// path is not found on every Blueprint route, and the other company's unit is not changed.
#[tokio::test]
async fn blueprint_ui_foreign_unit_under_the_owners_path_is_not_found() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let theirs = f
        .departments()
        .create_department(
            f.stranger.id,
            f.foreign.id,
            crate::application::ports::department::DepartmentWrite {
                name: "Theirs".into(),
                slug: "theirs".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let path = || Path((f.company.id, theirs.as_uuid()));
    let ws = || workspace(&f, &f.owner);
    let (yaml, _) = blueprints_of(&f)
        .export_for_page(f.stranger.id, f.foreign.id, theirs)
        .await
        .unwrap();
    let renamed = yaml.replace("name: Theirs\n", "name: Taken\n");
    let found = [
        denied(
            export_panel(ws(), path()).await,
            StatusCode::NOT_FOUND,
            "Theirs",
        )
        .await,
        denied(
            download(ws(), path()).await,
            StatusCode::NOT_FOUND,
            "Theirs",
        )
        .await,
        denied(
            history_panel(ws(), path()).await,
            StatusCode::NOT_FOUND,
            "Theirs",
        )
        .await,
        denied(
            import_panel(ws(), path(), Query(ImportQuery::default())).await,
            StatusCode::NOT_FOUND,
            "Theirs",
        )
        .await,
        denied(
            previewed(
                &f,
                &f.owner,
                theirs,
                &[("document", None, renamed.as_bytes())],
            )
            .await,
            StatusCode::NOT_FOUND,
            "Theirs",
        )
        .await,
        denied(
            apply(ws(), path(), apply_form(&renamed, "a".repeat(64), "k", "")).await,
            StatusCode::NOT_FOUND,
            "Theirs",
        )
        .await,
    ];
    assert_eq!(found.len(), 6);
    let (still, _) = blueprints_of(&f)
        .export_for_page(f.stranger.id, f.foreign.id, theirs)
        .await
        .unwrap();
    assert_eq!(still, yaml);
}
