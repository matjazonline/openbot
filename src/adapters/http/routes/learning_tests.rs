//! Real-router HTTP JSON API, HTMX UI, CSRF, parent-scope, and cross-tenant contract tests
//! for feedback learning (`plan/.archive/feedback-learning` 01 Batch D).
use std::sync::Arc;

use axum::{
    body::Body,
    http::{Method, Request, StatusCode, header},
};
use serde_json::{Value, json};
use tower::ServiceExt;
use uuid::Uuid;

use super::*;
use crate::{
    adapters::http::routes::authorization_test_support::Fixture,
    application::{
        learning::LearningUseCases,
        ports::{channel::ChannelWrite, department::DepartmentWrite},
        session::{SessionId, VerifiedSession},
    },
};

struct RouterHarness {
    app: axum::Router,
    uc: Arc<LearningUseCases>,
}

impl RouterHarness {
    fn new(f: &Fixture) -> Self {
        let uc = Arc::new(LearningUseCases::new(f.persistence.clone()));
        let workflow =
            crate::infra::workflow::WorkflowEngine::for_tests(f.persistence.as_ref().clone())
                .services();
        let skills = Arc::new(crate::use_cases::skill::SkillUseCases::new(
            f.persistence.clone(),
            f.persistence.clone(),
            f.persistence.clone(),
        ));
        let state = LearningRouteState {
            learning_use_cases: uc.clone(),
            skill_use_cases: skills,
            workflow,
        };
        let app = router_for::<LearningRouteState>().with_state(state).layer(
            axum::middleware::from_fn_with_state(
                crate::adapters::http::routes::ui::stream_tests::test_config(),
                crate::adapters::http::security::browser_security,
            ),
        );
        Self { app, uc }
    }

    async fn json_req(
        &self,
        actor: Uuid,
        method: Method,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "localhost");
        let payload = if let Some(val) = body {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
            Body::from(val.to_string())
        } else {
            Body::empty()
        };
        let mut req = builder.body(payload).unwrap();
        req.extensions_mut().insert(VerifiedSession {
            user_id: actor,
            session_id: SessionId(Uuid::new_v4()),
        });
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
            .await
            .unwrap();
        let parsed = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
        (status, parsed)
    }

    async fn ui_req(
        &self,
        actor: Uuid,
        method: Method,
        uri: &str,
        form: Option<&str>,
        origin: &str,
    ) -> (StatusCode, String) {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "localhost")
            .header(header::COOKIE, "session=signed")
            .header(header::ORIGIN, origin);
        let payload = if let Some(encoded) = form {
            builder = builder.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
            Body::from(encoded.to_owned())
        } else {
            Body::empty()
        };
        let mut req = builder.body(payload).unwrap();
        req.extensions_mut().insert(VerifiedSession {
            user_id: actor,
            session_id: SessionId(Uuid::new_v4()),
        });
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
            .await
            .unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }
}

async fn seed_workflow(f: &Fixture, company_id: Uuid, dept_id: Uuid, source: &str) -> Uuid {
    let wf = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO workflow_definitions \
             (company_id, id, managing_department_id, revision, title, description, source) \
         VALUES ($1, $2, $3, 1, 'WF', '', $4)",
    )
    .bind(company_id)
    .bind(wf)
    .bind(dept_id)
    .bind(source)
    .execute(f.persistence.pool())
    .await
    .unwrap();
    wf
}

#[tokio::test]
async fn learning_fold_ui_skill_attachments_show_visible_targets_and_count_hidden_ones() {
    use crate::{
        application::ports::department::DepartmentRoleAssignment,
        entities::{department::DepartmentRole, skill::LayerSkillTarget, transport::PrincipalId},
        use_cases::skill::{SkillUseCases, SkillWrite},
    };
    let Some(f) = Fixture::new().await else {
        return;
    };
    let departments = f.departments();
    let mut ids = Vec::new();
    for (name, slug) in [
        ("Visible queue", "visible-queue"),
        ("Private sibling", "private-sibling"),
    ] {
        ids.push(
            departments
                .create_department(
                    f.owner.id,
                    f.company.id,
                    DepartmentWrite {
                        name: name.into(),
                        slug: slug.into(),
                        ..Default::default()
                    },
                    None,
                )
                .await
                .unwrap()
                .id,
        );
    }
    let principal: Uuid = sqlx::query_scalar(
        "SELECT principal_id FROM department_members WHERE company_id=$1 AND root_user_id=$2",
    )
    .bind(f.company.id)
    .bind(f.member.id)
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    departments
        .assign_role(
            f.owner.id,
            f.company.id,
            ids[0],
            DepartmentRoleAssignment {
                principal: PrincipalId::new(principal),
                role: DepartmentRole::Lead,
                decider: false,
            },
        )
        .await
        .unwrap();
    let skills = SkillUseCases::new(
        f.persistence.clone(),
        f.persistence.clone(),
        f.persistence.clone(),
    );
    let skill = skills
        .create_company(
            f.owner.id,
            f.company.id,
            Some(ids[0].as_uuid()),
            SkillWrite {
                slug: "shared-fold-target".into(),
                name: "Shared fold target".into(),
                description: "Guide for the queue.".into(),
                instructions: "Check the queue.".into(),
                created_by: None,
                access_level: None,
                files: None,
                required_tools: None,
            },
        )
        .await
        .unwrap();
    for department in &ids {
        skills
            .attach_layer_skill(
                f.owner.id,
                f.company.id,
                LayerSkillTarget::Department {
                    department_id: department.as_uuid(),
                },
                skill.id,
            )
            .await
            .unwrap();
    }
    let harness = RouterHarness::new(&f);
    let url = format!(
        "/ui/departments/{}/learnings/fold?company_id={}",
        ids[0].as_uuid(),
        f.company.id
    );
    for (viewer, can_see_sibling) in [(f.owner.id, true), (f.member.id, false)] {
        let (status, html) = harness
            .ui_req(viewer, Method::GET, &url, None, "http://localhost")
            .await;
        assert_eq!(status, StatusCode::OK, "{html}");
        assert!(html.contains("department · Visible queue"));
        assert!(html.contains("This fold creates a new skill for this scope"));
        assert_eq!(html.contains("Private sibling"), can_see_sibling);
        assert_eq!(
            html.contains("1 more attachment(s) outside your view"),
            !can_see_sibling
        );
    }
}

#[tokio::test]
async fn learning_http_views_and_json_api() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let h = RouterHarness::new(&f);
    sqlx::query(
        "INSERT INTO company_model_connections \
             (company_id, unit_id, provider, api_key, models, default_for_unit) \
         SELECT $1, id, 'openai', 'sk-test-learning', ARRAY['gpt-4o-mini'], true \
           FROM departments \
          WHERE company_id = $1 AND is_root",
    )
    .bind(f.company.id)
    .execute(f.persistence.pool())
    .await
    .unwrap();
    let departments = f.departments();
    let dept_a = departments
        .create_department(
            f.owner.id,
            f.company.id,
            DepartmentWrite {
                name: "Support <Ops>".into(),
                slug: "support-ops".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    let dept_b = departments
        .create_department(
            f.owner.id,
            f.company.id,
            DepartmentWrite {
                name: "Billing".into(),
                slug: "billing".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    let foreign_dept = departments
        .create_department(
            f.stranger.id,
            f.foreign.id,
            DepartmentWrite {
                name: "Foreign Dept".into(),
                slug: "foreign-dept".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();

    // Private desk, public desk, and a team room in dept_a, plus a second desk in dept_b.
    let desk_a = crate::adapters::persistence::test_support::create_channel(
        f.persistence.as_ref(),
        f.company.id,
        ChannelWrite {
            name: "Private Desk".into(),
            slug: "private-desk".into(),
            description: None,
            alias_slugs: vec![],
            participant_emails: None,
            enabled: true,
            add_3rd_party: true,
            created_by: None,
            department_id: Some(dept_a.id),
        },
    )
    .await
    .unwrap();
    let public_desk = crate::adapters::persistence::test_support::create_channel(
        f.persistence.as_ref(),
        f.company.id,
        ChannelWrite {
            name: "Public Support".into(),
            slug: "public-support".into(),
            description: None,
            alias_slugs: vec![],
            participant_emails: Some(vec!["@public".into()]),
            enabled: true,
            add_3rd_party: true,
            created_by: None,
            department_id: Some(dept_a.id),
        },
    )
    .await
    .unwrap();
    let desk_b = crate::adapters::persistence::test_support::create_channel(
        f.persistence.as_ref(),
        f.company.id,
        ChannelWrite {
            name: "Billing Desk".into(),
            slug: "billing-desk".into(),
            description: None,
            alias_slugs: vec![],
            participant_emails: None,
            enabled: true,
            add_3rd_party: true,
            created_by: None,
            department_id: Some(dept_b.id),
        },
    )
    .await
    .unwrap();
    let room_id = f
        .channels
        .create_room(
            f.owner.id,
            f.company.id,
            crate::application::ports::channel::RoomCreate {
                settings: ChannelWrite {
                    name: "Team Room".into(),
                    slug: "team-room".into(),
                    enabled: true,
                    department_id: Some(dept_a.id),
                    ..ChannelWrite::default()
                },
                members: vec![],
            },
        )
        .await
        .unwrap()
        .id;

    let wf_source = "version: 1\nname: Triage\nsteps:\n  draft:\n    type: agent.run\n    with:\n      agent: a\n      prompt: hi\n";
    let wf_a = seed_workflow(&f, f.company.id, dept_a.id.as_uuid(), wf_source).await;
    let wf_b = seed_workflow(&f, f.company.id, dept_b.id.as_uuid(), wf_source).await;
    let foreign_wf = seed_workflow(&f, f.foreign.id, foreign_dept.id.as_uuid(), wf_source).await;

    let cid = f.company.id;
    let fid = f.foreign.id;
    let da = dept_a.id.as_uuid();
    let db = dept_b.id.as_uuid();

    // ---------- 1. JSON API: all 10 routes + deny_unknown_fields + F4 preserve access_level ----------

    // Unknown field rejected with 422.
    let (st, _) = h
        .json_req(
            f.owner.id,
            Method::POST,
            &format!("/api/companies/{cid}/departments/{da}/learnings"),
            Some(json!({"text": "ok", "bogus": true})),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    // Department add (L6), list, mode change (and stale revision 409).
    let (st, dept_created) = h
        .json_req(
            f.owner.id,
            Method::POST,
            &format!("/api/companies/{cid}/departments/{da}/learnings"),
            Some(json!({"text": "Use <policy> & verify", "access_level": 6})),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    let dept_lid = dept_created["id"].as_str().unwrap().to_owned();
    assert_eq!(dept_created["access_level"], 6);

    let (st, dept_list) = h
        .json_req(
            f.owner.id,
            Method::GET,
            &format!("/api/companies/{cid}/departments/{da}/learnings"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(dept_list["active"].as_array().unwrap().len(), 1);

    let (st, mode_resp) = h
        .json_req(
            f.owner.id,
            Method::PUT,
            &format!("/api/companies/{cid}/departments/{da}/learning-mode"),
            Some(json!({"mode": "auto", "expected_revision": 0, "reason": "Enable auto"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mode_resp["revision"], 1);
    assert_eq!(mode_resp["mode"], "auto");

    let (st, _) = h
        .json_req(
            f.owner.id,
            Method::PUT,
            &format!("/api/companies/{cid}/departments/{da}/learning-mode"),
            Some(json!({"mode": "review", "expected_revision": 0, "reason": "Stale"})),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // F4: JSON supersede omitting access_level preserves L6 (never silently downgrades to L0).
    let (st, dept_sup) = h
        .json_req(
            f.owner.id,
            Method::POST,
            &format!("/api/companies/{cid}/learnings/{dept_lid}/supersede"),
            Some(json!({"text": "Refined <policy> & verify"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(dept_sup["access_level"], 6);
    let dept_lid_v2 = dept_sup["id"].as_str().unwrap().to_owned();

    // Desk JSON API: add, list, mode override, public desk auto -> 400, room -> 404.
    let (st, desk_created) = h
        .json_req(
            f.owner.id,
            Method::POST,
            &format!("/api/companies/{cid}/channels/{}/learnings", desk_a.id),
            Some(json!({"text": "Desk JSON rule"})),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    let desk_lid = desk_created["id"].as_str().unwrap().to_owned();

    let (st, desk_list) = h
        .json_req(
            f.owner.id,
            Method::GET,
            &format!("/api/companies/{cid}/channels/{}/learnings", desk_a.id),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(desk_list["active"].as_array().unwrap().len(), 1);

    let (st, desk_mode) = h
        .json_req(
            f.owner.id,
            Method::PUT,
            &format!("/api/companies/{cid}/channels/{}/learning-mode", desk_a.id),
            Some(json!({"mode": "review", "expected_revision": 0, "reason": "Desk review"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(desk_mode["effective_mode"], "review");

    let (st, _) = h
        .json_req(
            f.owner.id,
            Method::PUT,
            &format!(
                "/api/companies/{cid}/channels/{}/learning-mode",
                public_desk.id
            ),
            Some(json!({"mode": "auto", "expected_revision": 0, "reason": "Forbidden auto"})),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let (st, _) = h
        .json_req(
            f.owner.id,
            Method::GET,
            &format!("/api/companies/{cid}/channels/{room_id}/learnings"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Workflow JSON API: add, list, retire.
    let (st, wf_created) = h
        .json_req(
            f.owner.id,
            Method::POST,
            &format!("/api/companies/{cid}/workflows/{wf_a}/learnings"),
            Some(json!({"step_key": "draft", "kind": "rule", "text": "Keep drafts short"})),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    let wf_lid = wf_created["id"].as_str().unwrap().to_owned();

    let (st, wf_list) = h
        .json_req(
            f.owner.id,
            Method::GET,
            &format!("/api/companies/{cid}/workflows/{wf_a}/learnings"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(wf_list["active"].as_array().unwrap().len(), 1);

    let (st, retired) = h
        .json_req(
            f.owner.id,
            Method::POST,
            &format!("/api/companies/{cid}/learnings/{wf_lid}/retire"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(retired["state"]["state"], "retired");
    assert_eq!(retired["state"]["reason"], "manual");

    // ---------- 2. Cross-tenant 404 on every JSON API route (valid foreign IDs) ----------
    for (method, path, body) in [
        (
            Method::GET,
            format!(
                "/api/companies/{cid}/departments/{}/learnings",
                foreign_dept.id.as_uuid()
            ),
            None,
        ),
        (
            Method::POST,
            format!(
                "/api/companies/{cid}/departments/{}/learnings",
                foreign_dept.id.as_uuid()
            ),
            Some(json!({"text": "x"})),
        ),
        (
            Method::PUT,
            format!(
                "/api/companies/{cid}/departments/{}/learning-mode",
                foreign_dept.id.as_uuid()
            ),
            Some(json!({"mode": "review", "expected_revision": 0, "reason": "x"})),
        ),
        (
            Method::GET,
            format!(
                "/api/companies/{cid}/channels/{}/learnings",
                f.foreign_channel
            ),
            None,
        ),
        (
            Method::POST,
            format!(
                "/api/companies/{cid}/channels/{}/learnings",
                f.foreign_channel
            ),
            Some(json!({"text": "x"})),
        ),
        (
            Method::PUT,
            format!(
                "/api/companies/{cid}/channels/{}/learning-mode",
                f.foreign_channel
            ),
            Some(json!({"mode": "review", "expected_revision": 0, "reason": "x"})),
        ),
        (
            Method::GET,
            format!("/api/companies/{cid}/workflows/{foreign_wf}/learnings"),
            None,
        ),
        (
            Method::POST,
            format!("/api/companies/{cid}/workflows/{foreign_wf}/learnings"),
            Some(json!({"step_key": "draft", "kind": "rule", "text": "x"})),
        ),
        (
            Method::POST,
            format!("/api/companies/{fid}/learnings/{dept_lid_v2}/supersede"),
            Some(json!({"text": "hijack"})),
        ),
        (
            Method::POST,
            format!("/api/companies/{fid}/learnings/{dept_lid_v2}/retire"),
            None,
        ),
    ] {
        let actor = if path.contains(&fid.to_string()) {
            f.stranger.id
        } else {
            f.owner.id
        };
        let (st, _) = h.json_req(actor, method, &path, body).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "expected 404 for {path}");
    }

    // ---------- 3. UI HTMX endpoints (all 12 handlers) + F1 parent-scope mismatch 404 + room 404 ----------
    let same = "http://localhost";

    // Department UI: mode, add, F1 mismatched parent -> 404, supersede, retire, escaping.
    let (st, html) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!("/ui/departments/{da}/learning-mode?company_id={cid}"),
            Some("mode=review&expected_revision=1&reason=Manual+check"),
            same,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(html.contains("Learning mode saved."), "{html}");
    assert!(html.contains("never applies changes influenced by runs answering outsiders"));

    let (st, html) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!("/ui/departments/{da}/learnings?company_id={cid}"),
            Some("text=Escape+%3Cscript%3E+rule&access_level=0"),
            same,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(html.contains("Escape &lt;script&gt; rule"), "{html}");
    assert!(!html.contains("<script>"), "{html}");

    // F1: trying to retire/supersede dept_a's learning through dept_b's URL must return 404 without mutating.
    let (st, _) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!("/ui/departments/{db}/learnings/{dept_lid_v2}/retire?company_id={cid}"),
            None,
            same,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!("/ui/departments/{db}/learnings/{dept_lid_v2}/supersede?company_id={cid}"),
            Some("text=Hijack&access_level=0"),
            same,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Matching parent succeeds on supersede (with blank label -> S1) and retire.
    let (st, html) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!("/ui/departments/{da}/learnings/{dept_lid_v2}/supersede?company_id={cid}"),
            Some("text=UI+updated+rule&label=&access_level=6"),
            same,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(html.contains("Rule updated."), "{html}");

    let (st, html) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!("/ui/departments/{da}/learnings/{dept_lid_v2}/retire?company_id={cid}"),
            None,
            same,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(html.contains("already retired"), "{html}");

    // Desk UI: GET card (200 on desk, 404 on room, 404 on foreign), mode, add, F1 mismatch 404, supersede, retire.
    let (st, html) = h
        .ui_req(
            f.owner.id,
            Method::GET,
            &format!("/ui/channels/{}/learning?company_id={cid}", public_desk.id),
            None,
            same,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        html.contains(
            "Public desks cannot use automatic learning mode; inherited Auto runs as Review."
        ),
        "{html}"
    );
    assert!(!html.contains(r#"value="auto""#), "{html}");

    let (st, _) = h
        .ui_req(
            f.owner.id,
            Method::GET,
            &format!("/ui/channels/{room_id}/learning?company_id={cid}"),
            None,
            same,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _) = h
        .ui_req(
            f.owner.id,
            Method::GET,
            &format!(
                "/ui/channels/{}/learning?company_id={cid}",
                f.foreign_channel
            ),
            None,
            same,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, html) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!("/ui/channels/{}/learning-mode?company_id={cid}", desk_a.id),
            Some("mode=&expected_revision=1&reason=Inherit+dept"),
            same,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(html.contains("Desk learning override saved."), "{html}");

    let (st, html) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!("/ui/channels/{}/learnings?company_id={cid}", desk_a.id),
            Some("text=UI+desk+rule&access_level=0"),
            same,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(html.contains("Desk rule added."), "{html}");

    // F1: desk_b cannot retire or supersede desk_a's learning.
    let (st, _) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!(
                "/ui/channels/{}/learnings/{desk_lid}/retire?company_id={cid}",
                desk_b.id
            ),
            None,
            same,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, html) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!(
                "/ui/channels/{}/learnings/{desk_lid}/supersede?company_id={cid}",
                desk_a.id
            ),
            Some("text=UI+desk+rule+v2&access_level=0"),
            same,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(html.contains("Desk rule updated."), "{html}");

    let (st, _) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!(
                "/ui/channels/{}/learnings/{desk_lid}/retire?company_id={cid}",
                desk_a.id
            ),
            None,
            same,
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    // Workflow UI: add (active + orphaned), F1 mismatch 404, supersede, retire.
    let (st, html) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!("/ui/workflows/{wf_a}/learnings?company_id={cid}"),
            Some("step_key=removed_step&kind=rule&text=Old+step+guidance&access_level=0"),
            same,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(html.contains("Orphaned step learnings"), "{html}");
    assert!(html.contains("removed_step"), "{html}");

    let wf_overview =
        h.uc.workflow_overview(f.owner.id, CompanyId::new(cid), WorkflowId::new(wf_a))
            .await
            .unwrap();
    let orphan_id = wf_overview.active[0].id.as_uuid();

    // F1: wf_b cannot supersede or retire wf_a's step learning.
    let (st, _) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!("/ui/workflows/{wf_b}/learnings/{orphan_id}/retire?company_id={cid}"),
            None,
            same,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, html) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!("/ui/workflows/{wf_a}/learnings/{orphan_id}/supersede?company_id={cid}"),
            Some("text=Updated+step+guidance&access_level=0"),
            same,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(html.contains("Step learning updated."), "{html}");

    let wf_overview_v2 =
        h.uc.workflow_overview(f.owner.id, CompanyId::new(cid), WorkflowId::new(wf_a))
            .await
            .unwrap();
    let orphan_v2 = wf_overview_v2.active[0].id.as_uuid();
    let (st, html) = h
        .ui_req(
            f.owner.id,
            Method::POST,
            &format!("/ui/workflows/{wf_a}/learnings/{orphan_v2}/retire?company_id={cid}"),
            None,
            same,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(html.contains("Step learning retired."), "{html}");

    // ---------- 4. Department workspace `?tab=learning`: manager 200 vs non-manager 404 ----------
    let workspace = Arc::new(
        crate::application::department_workspace::DepartmentWorkspace::new(
            f.departments(),
            Arc::new(
                crate::adapters::persistence::department::PostgresDepartments::new(
                    f.persistence.as_ref().clone(),
                    crate::adapters::persistence::test_support::provisioning_templates(),
                ),
            ),
            f.attention.clone(),
            f.persistence.clone(),
            f.persistence.clone(),
            f.companies.clone(),
            f.persistence.clone(),
        ),
    );
    let url = format!("/ui/departments/{da}?company_id={cid}&tab=learning");
    let (member_status, member_body) =
        crate::adapters::http::routes::department_workspace::serve_for_tests_with_learning(
            f.member.clone(),
            workspace.clone(),
            f.companies.clone(),
            Some(h.uc.clone()),
            &url,
        )
        .await;
    assert_eq!(member_status, StatusCode::NOT_FOUND, "{member_body}");

    let (owner_status, owner_html) =
        crate::adapters::http::routes::department_workspace::serve_for_tests_with_learning(
            f.owner.clone(),
            workspace,
            f.companies.clone(),
            Some(h.uc.clone()),
            &url,
        )
        .await;
    assert_eq!(owner_status, StatusCode::OK);
    assert!(
        owner_html.contains("Learning mode") && owner_html.contains("Escape &lt;script&gt; rule"),
        "{owner_html}"
    );
}

#[tokio::test]
async fn learning_every_ui_write_refuses_cross_origin_cookie_post() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let h = RouterHarness::new(&f);
    for pattern in UI_WRITE_ROUTES {
        let path = format!(
            "{}?company_id={}",
            pattern
                .replace("{department_id}", &Uuid::new_v4().to_string())
                .replace("{channel_id}", &Uuid::new_v4().to_string())
                .replace("{workflow_id}", &Uuid::new_v4().to_string())
                .replace("{learning_id}", &Uuid::new_v4().to_string()),
            f.company.id
        );
        assert!(!path.contains('{'), "{path}");
        let (foreign_status, _) = h
            .ui_req(
                f.owner.id,
                Method::POST,
                &path,
                None,
                "https://foreign.example",
            )
            .await;
        assert_eq!(
            foreign_status,
            StatusCode::FORBIDDEN,
            "cross-origin cookie POST must be refused with 403 on real route {path}"
        );
        let (same_status, _) = h
            .ui_req(f.owner.id, Method::POST, &path, None, "http://localhost")
            .await;
        assert_ne!(
            same_status,
            StatusCode::FORBIDDEN,
            "same-origin POST must pass CSRF check on real route {path}"
        );
    }
}

/// Browser fixtures for `scripts/tests/learning-browser.mjs` (`plan/.archive/feedback-learning` 06): the
/// department Learning section and the desk Learning page as the real router renders them, plus
/// the router's own responses to the mode, add and retire forms the protocol submits.
#[tokio::test]
#[ignore = "writes browser fixtures; run by scripts/check-support.sh"]
async fn dump_learning_browser_fixtures() {
    let directory = std::path::PathBuf::from(
        std::env::var_os("LEARNING_BROWSER_FIXTURES").expect("set LEARNING_BROWSER_FIXTURES"),
    );
    std::fs::create_dir_all(&directory).unwrap();
    let Some(f) = Fixture::new().await else {
        panic!("browser fixtures need the test database");
    };
    let h = RouterHarness::new(&f);
    sqlx::query(
        "INSERT INTO company_model_connections \
             (company_id, unit_id, provider, api_key, models, default_for_unit) \
         SELECT $1, id, 'openai', 'sk-test-learning', ARRAY['gpt-4o-mini'], true \
           FROM departments \
          WHERE company_id = $1 AND is_root",
    )
    .bind(f.company.id)
    .execute(f.persistence.pool())
    .await
    .unwrap();
    let dept = f
        .departments()
        .create_department(
            f.owner.id,
            f.company.id,
            DepartmentWrite {
                name: "Support".into(),
                slug: "support".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    let desk = |name: &str, slug: &str, public: bool| ChannelWrite {
        name: name.into(),
        slug: slug.into(),
        description: None,
        alias_slugs: vec![],
        participant_emails: public.then(|| vec!["@public".into()]),
        enabled: true,
        add_3rd_party: true,
        created_by: None,
        department_id: Some(dept.id),
    };
    let members = crate::adapters::persistence::test_support::create_channel(
        f.persistence.as_ref(),
        f.company.id,
        desk("Support Desk", "support-desk", false),
    )
    .await
    .unwrap();
    let public = crate::adapters::persistence::test_support::create_channel(
        f.persistence.as_ref(),
        f.company.id,
        desk("Public Inbox", "public-inbox", true),
    )
    .await
    .unwrap();
    let company = crate::domain::workflow::CompanyId::new(f.company.id);
    let rule =
        h.uc.add_manual(
            f.owner.id,
            company,
            crate::application::learning::AddLearning {
                scope: crate::entities::learning::LearningScope::Department {
                    department_id: dept.id,
                },
                kind: crate::entities::learning::LearningKind::Rule,
                text: "Confirm the order number before refunding.".into(),
                label: None,
                access_level: crate::entities::access_level::AccessLevel::PUBLIC,
            },
        )
        .await
        .unwrap();
    let cid = f.company.id;
    let d = dept.id.as_uuid();
    let same = "http://localhost";
    let page = |title: &str, body: &str| {
        crate::adapters::http::pages::base_layout(title, &format!("<main>{body}</main>"))
    };
    // Shared references keep the request closures `Copy`.
    let (h, f) = (&h, &f);
    let get = |uri: String| async move {
        let (status, html) = h.ui_req(f.owner.id, Method::GET, &uri, None, same).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {html}");
        html
    };
    let post = |uri: String, form: String| async move {
        let (status, html) = h
            .ui_req(f.owner.id, Method::POST, &uri, Some(&form), same)
            .await;
        assert_eq!(status, StatusCode::OK, "{uri}: {html}");
        html
    };
    let write = |name: &str, html: String| std::fs::write(directory.join(name), html).unwrap();

    let section = get(format!(
        "/ui/departments/{d}/learnings/panel?company_id={cid}"
    ))
    .await;
    write("department.html", page("Learning", &section));
    let revision =
        h.uc.department_overview(f.owner.id, company, dept.id)
            .await
            .unwrap()
            .settings
            .revision;
    write(
        "department-mode.html",
        post(
            format!("/ui/departments/{d}/learning-mode?company_id={cid}"),
            format!("expected_revision={revision}&mode=review&reason=Pilot+learning"),
        )
        .await,
    );
    write(
        "department-added.html",
        post(
            format!("/ui/departments/{d}/learnings?company_id={cid}"),
            "text=Quote+prices+in+EUR.&access_level=0".into(),
        )
        .await,
    );
    write(
        "department-retired.html",
        post(
            format!(
                "/ui/departments/{d}/learnings/{}/retire?company_id={cid}",
                rule.id.as_uuid()
            ),
            String::new(),
        )
        .await,
    );
    for (name, channel) in [("desk.html", members.id), ("desk-public.html", public.id)] {
        let card = get(format!("/ui/channels/{channel}/learning?company_id={cid}")).await;
        write(name, page("Desk learning", &card));
    }
    let desk_revision =
        h.uc.desk_overview(f.owner.id, company, members.id)
            .await
            .unwrap()
            .settings
            .revision;
    write(
        "desk-mode.html",
        post(
            format!("/ui/channels/{}/learning-mode?company_id={cid}", members.id),
            format!("expected_revision={desk_revision}&mode=auto&reason=Trusted+desk"),
        )
        .await,
    );
    write(
        "app.js",
        crate::adapters::http::pages::application_javascript().to_owned(),
    );
    write(
        "theme-init.js",
        crate::adapters::http::pages::theme_init_javascript().to_owned(),
    );
}
