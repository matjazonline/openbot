//! `blueprint_export_authorization_` (plan 10, 01D.2): the export route answers the people who
//! manage the unit -- the owner, a root admin, its lead, its deciding sponsor -- and gives anyone
//! else, a plain member who reads the unit's desks included, the stranger's `404`.
use super::super::super::authorization_test_support::{Fixture, denied};
use super::*;
use crate::application::blueprint::parse::parse;
use crate::application::ports::department::GoalWrite;
use axum::http::{HeaderMap, HeaderValue, header};

fn blueprints(f: &Fixture) -> Arc<BlueprintUseCases> {
    Arc::new(BlueprintUseCases::new(
        f.persistence.clone(),
        f.persistence.clone(),
        Arc::new(
            crate::adapters::persistence::blueprint_apply::PostgresBlueprintApply::new(
                (*f.persistence).clone(),
                crate::adapters::persistence::test_support::provisioning_templates(),
            ),
        ),
        crate::use_cases::agent::SpamScanning::Available,
        crate::adapters::persistence::test_support::provisioning_templates().blueprint(),
    ))
}

fn accept(media: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::ACCEPT, HeaderValue::from_str(media).unwrap());
    headers
}

async fn exported(
    f: &Fixture,
    user: &crate::entities::user::User,
    company: Uuid,
    unit: DepartmentId,
    headers: HeaderMap,
) -> AppResult<axum::response::Response> {
    export_blueprint(
        State(blueprints(f)),
        Fixture::auth(user),
        Path((company, unit.as_uuid())),
        headers,
    )
    .await
}

async fn body(response: axum::response::Response) -> (String, Vec<u8>) {
    assert_eq!(response.status(), StatusCode::OK);
    let content_type = response.headers()[header::CONTENT_TYPE]
        .to_str()
        .unwrap()
        .to_owned();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap()
        .to_vec();
    (content_type, bytes)
}

async fn principal_of(f: &Fixture, user: Uuid) -> crate::entities::transport::PrincipalId {
    crate::entities::transport::PrincipalId::new(
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND user_id = $2")
            .bind(f.company.id)
            .bind(user)
            .fetch_one(f.persistence.pool())
            .await
            .unwrap(),
    )
}

#[tokio::test]
async fn blueprint_export_authorization_admits_managers_and_hides_the_unit_from_everyone_else() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let d = f.delegation().await;
    // A goal under the managed unit whose deciding sponsor is the plain member.
    let goal = f
        .departments()
        .create_department(
            f.owner.id,
            f.company.id,
            DepartmentWrite {
                name: "Pilot".into(),
                slug: "pilot".into(),
                parent_id: Some(d.unit),
                goal: Some(GoalWrite {
                    target_date: None,
                    sponsors: vec![principal_of(&f, f.member.id).await],
                }),
                ..DepartmentWrite::default()
            },
            None,
        )
        .await
        .expect("a goal")
        .id;

    for user in [&f.owner, &d.admin, &d.lead] {
        let (content_type, bytes) = body(
            exported(&f, user, f.company.id, d.unit, HeaderMap::new())
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(content_type, "application/json");
        let document = parse(&bytes, Encoding::Json).unwrap();
        assert_eq!(document.unit.slug.as_str(), "managed");
        assert_eq!(document.unit.units[0].slug.as_str(), "pilot");
    }
    let (content_type, bytes) = body(
        exported(
            &f,
            &d.lead,
            f.company.id,
            d.unit,
            accept("text/html, application/yaml;q=0.9"),
        )
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(content_type, "application/yaml");
    assert_eq!(
        parse(&bytes, Encoding::Yaml).unwrap().unit.slug.as_str(),
        "managed"
    );
    // The deciding sponsor manages the goal, and only the goal.
    body(
        exported(&f, &f.member, f.company.id, goal, HeaderMap::new())
            .await
            .unwrap(),
    )
    .await;

    let refusals = [
        (&d.sibling, f.company.id, d.unit),
        (&f.member, f.company.id, d.unit),
        (&f.stranger, f.company.id, d.unit),
        (&f.owner, f.foreign.id, d.unit),
        (&d.lead, f.company.id, d.sibling_unit),
    ];
    for (user, company, unit) in refusals {
        denied(
            exported(&f, user, company, unit, HeaderMap::new()).await,
            StatusCode::NOT_FOUND,
            &f.foreign.name,
        )
        .await;
    }
}

fn content(media: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_str(media).unwrap());
    headers
}

async fn planned(
    f: &Fixture,
    user: &crate::entities::user::User,
    company: Uuid,
    unit: DepartmentId,
    headers: HeaderMap,
    source: &str,
) -> AppResult<axum::response::Response> {
    plan_blueprint(
        State(blueprints(f)),
        Fixture::auth(user),
        Path((company, unit.as_uuid())),
        headers,
        axum::body::Bytes::copy_from_slice(source.as_bytes()),
    )
    .await
    .map(IntoResponse::into_response)
}

/// `blueprint_plan_authorization_` (02D.2, 02C.3): the plan route answers the unit's managers, with
/// each operation marked by whether this viewer could perform it, and `404` to anyone else.
#[tokio::test]
async fn blueprint_plan_authorization_marks_what_the_viewer_cannot_do_and_hides_the_unit() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let d = f.delegation().await;
    let member = principal_of(&f, f.member.id).await;
    let member_slug: String = sqlx::query_scalar(
        "SELECT slug::text FROM addresses WHERE company_id = $1 AND principal_id = $2",
    )
    .bind(f.company.id)
    .bind(member.as_uuid())
    .fetch_one(f.persistence.pool())
    .await
    .unwrap();
    // A skill (the unit's own), a reviewer and a charter (both its parent's: 10B-P03-D1 r2.1).
    let source = format!(
        "format_version: 1\nunit:\n  slug: managed\n  charter: Plan ahead.\n  roles: {{reviewers: [{member_slug}]}}\n  skills: [{{slug: plan-ahead, name: Plan, description: Plans., instructions: Plan.}}]\n"
    );
    let response = planned(
        &f,
        &d.lead,
        f.company.id,
        d.unit,
        content("application/yaml"),
        &source,
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(body["plan_digest"].is_string(), "{body}");
    let marks: Vec<(String, bool)> = body["operations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|operation| {
            (
                operation["op"].as_str().unwrap().to_owned(),
                operation["permitted"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        marks,
        [
            ("create_skill".into(), true),
            ("assign_role".into(), false),
            ("update_unit".into(), false)
        ],
        "the lead may add the unit's skills but neither assign its roles nor change its settings"
    );
    // The owner may do both; the same plan has the same digest for both viewers.
    let response = planned(
        &f,
        &f.owner,
        f.company.id,
        d.unit,
        content("application/yaml"),
        &source,
    )
    .await
    .unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let owner: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(owner["plan_digest"], body["plan_digest"]);
    assert!(
        owner["operations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|operation| operation["permitted"] == true)
    );

    // JSON is the default body; a document over the bound is refused before it is planned.
    let json = planned(
        &f,
        &d.lead,
        f.company.id,
        d.unit,
        HeaderMap::new(),
        "{\"format_version\": 1, \"unit\": {\"slug\": \"managed\"}}",
    )
    .await
    .unwrap();
    assert_eq!(json.status(), StatusCode::OK);
    let oversized = format!(
        "{{\"format_version\": 1, \"unit\": {{\"slug\": \"managed\", \"charter\": \"{}\"}}}}",
        "x".repeat(crate::application::blueprint::parse::MAX_DOCUMENT_BYTES)
    );
    let refused = planned(
        &f,
        &d.lead,
        f.company.id,
        d.unit,
        HeaderMap::new(),
        &oversized,
    )
    .await;
    assert!(
        matches!(&refused, Err(AppError::BadRequest(message)) if message.starts_with("blueprint.too_large")),
        "{:?}",
        refused.as_ref().err()
    );

    let refusals = [
        (&d.sibling, f.company.id, d.unit),
        (&f.member, f.company.id, d.unit),
        (&f.stranger, f.company.id, d.unit),
        (&f.owner, f.foreign.id, d.unit),
        (&d.lead, f.company.id, d.sibling_unit),
    ];
    for (user, company, unit) in refusals {
        denied(
            planned(
                &f,
                user,
                company,
                unit,
                content("application/yaml"),
                &source,
            )
            .await,
            StatusCode::NOT_FOUND,
            &f.foreign.name,
        )
        .await;
    }
}

async fn applied(
    f: &Fixture,
    user: &crate::entities::user::User,
    company: Uuid,
    unit: DepartmentId,
    body: serde_json::Value,
) -> AppResult<axum::response::Response> {
    apply_blueprint(
        State(blueprints(f)),
        Fixture::auth(user),
        Path((company, unit.as_uuid())),
        Json(serde_json::from_value(body).unwrap()),
    )
    .await
}

async fn body_of(response: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// `blueprint_apply_authorization_` over the route (03D): the manager's previewed document
/// applies; a stale digest is `409` with the fresh one; a non-manager is `404`.
#[tokio::test]
async fn blueprint_apply_authorization_route_applies_answers_stale_and_hides_the_unit() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let d = f.delegation().await;
    let source = "format_version: 1\nunit:\n  slug: managed\n  skills: [{slug: routed, name: R, description: R., instructions: R.}]\n";
    let preview = body_of(
        planned(
            &f,
            &d.lead,
            f.company.id,
            d.unit,
            content("application/yaml"),
            source,
        )
        .await
        .unwrap(),
    )
    .await;
    let digest = preview["plan_digest"].as_str().unwrap().to_owned();
    let request = |plan_digest: &str, key: &str| {
        serde_json::json!({
            "document": source, "encoding": "yaml", "plan_digest": plan_digest, "key": key,
        })
    };
    let response = applied(&f, &d.lead, f.company.id, d.unit, request(&digest, "route"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = body_of(response).await;
    assert_eq!(body["operations"][0]["op"], "create_skill");
    assert_eq!(body["replayed"], false);
    // The same document planned against the earlier state is stale now.
    let response = applied(&f, &d.lead, f.company.id, d.unit, request(&digest, "again"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let body = body_of(response).await;
    assert_eq!(body["code"], "blueprint.stale");
    assert_ne!(body["plan_digest"], digest.as_str());
    // Anyone who does not manage the unit cannot tell it exists.
    let hidden = applied(
        &f,
        &f.member,
        f.company.id,
        d.unit,
        request(&digest, "hidden"),
    )
    .await;
    assert!(matches!(hidden, Err(AppError::NotFound(_))), "{hidden:?}");
}

#[tokio::test]
async fn blueprint_export_authorization_projects_only_current_installed_sandbox_standins() {
    Box::pin(ordinary_sandbox_export_route()).await;
}

async fn ordinary_sandbox_export_route() {
    use crate::adapters::{
        http::{auth::require_auth, session::SessionAuthority},
        persistence::{
            blueprint_apply::{PostgresBlueprintApply, sandbox_setup::PostgresSandboxSetup},
            company,
            test_support::{own_database, provisioning_templates, revoke_membership_now},
        },
    };
    use crate::application::{
        blueprint::operation::RefusalCode,
        ports::{
            channel::ChannelPersistence,
            sandbox_setup::{CloneCompanySetup, SandboxSetup},
        },
        workflow::{IdempotencyKey, WorkflowActor},
    };
    use crate::domain::workflow::CompanyId;
    use crate::entities::value_objects::ChannelSlug;
    use axum::{body::Body, extract::FromRef, http::Request};
    use tower::ServiceExt;

    #[derive(Clone)]
    struct ExportState {
        blueprints: Arc<BlueprintUseCases>,
        departments: Arc<DepartmentUseCases>,
    }

    impl FromRef<ExportState> for Arc<BlueprintUseCases> {
        fn from_ref(state: &ExportState) -> Self {
            state.blueprints.clone()
        }
    }

    impl FromRef<ExportState> for Arc<DepartmentUseCases> {
        fn from_ref(state: &ExportState) -> Self {
            state.departments.clone()
        }
    }

    let db = own_database()
        .await
        .expect("the route has an owned fixture");
    let fixture = Fixture::with_pool(db.pool.clone()).await;
    let delegation = fixture.delegation().await;
    let source = CompanyId::new(fixture.company.id);
    let source_root = company::root_on(&mut db.pool.acquire().await.unwrap(), source)
        .await
        .unwrap();
    let setup = PostgresSandboxSetup::new(
        PostgresBlueprintApply::new(
            fixture.persistence.as_ref().clone(),
            provisioning_templates(),
        ),
        crate::use_cases::agent::SpamScanning::Available,
    );
    let clone = setup
        .clone_setup(CloneCompanySetup {
            source,
            root: source_root,
            actor: WorkflowActor::authenticated(delegation.admin.id).unwrap(),
            key: IdempotencyKey::parse("ordinary-mounted-standin").unwrap(),
            label: "Export route candidate".into(),
            ttl: chrono::Duration::minutes(10),
            knowledge: Vec::new(),
        })
        .await
        .unwrap();
    let local_root = company::root_on(&mut db.pool.acquire().await.unwrap(), clone.company)
        .await
        .unwrap();
    let source_lead = principal_of(&fixture, delegation.lead.id).await;
    let standin = clone
        .manifest
        .standins
        .iter()
        .find(|standin| standin.source_principal == source_lead)
        .unwrap();
    let alias = format!(
        "sandbox-person-{}",
        standin.local_principal.as_uuid().simple()
    );
    let ordinary = blueprints(&fixture);
    let sessions = Arc::new(SessionAuthority::for_test(&fixture.config));
    let app = crate::adapters::http::routes::department::router_for::<ExportState>()
        .route_layer(axum::middleware::from_fn_with_state(
            sessions.clone(),
            require_auth,
        ))
        .with_state(ExportState {
            blueprints: ordinary.clone(),
            departments: fixture.departments(),
        });
    let get = |tenant: Uuid, unit: DepartmentId, user: Option<Uuid>| {
        let sessions = &sessions;
        let app = &app;
        async move {
            let path = format!("/api/companies/{tenant}/departments/{unit}/blueprint");
            let mut request = Request::get(path);
            if let Some(user) = user {
                let cookie = sessions.cookie_for_test(user).await;
                request = request.header(header::COOKIE, format!("session={}", cookie.value()));
            }
            app.clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap()
        }
    };
    let tenant = clone.company.as_uuid();
    let actor = Some(delegation.admin.id);
    for (company, user, status) in [
        (tenant, None, StatusCode::UNAUTHORIZED),
        (tenant, Some(fixture.stranger.id), StatusCode::NOT_FOUND),
        (tenant, Some(delegation.lead.id), StatusCode::NOT_FOUND),
        (fixture.foreign.id, actor, StatusCode::NOT_FOUND),
    ] {
        assert_eq!(get(company, local_root, user).await.status(), status);
    }
    let (_, bytes) = body(get(tenant, local_root, actor).await).await;
    let doc = parse(&bytes, Encoding::Json).unwrap();
    let local = doc
        .unit
        .units
        .iter()
        .find(|unit| unit.slug.as_str() == "managed")
        .unwrap();
    assert_eq!(
        local
            .roles
            .as_ref()
            .unwrap()
            .lead
            .as_ref()
            .unwrap()
            .0
            .as_ref()
            .unwrap()
            .as_str(),
        alias
    );
    assert!(!String::from_utf8_lossy(&bytes).contains(&standin.local_address));
    let (_, original) = body(get(source.as_uuid(), source_root, actor).await).await;
    assert!(!String::from_utf8_lossy(&original).contains(&alias));

    let refused = ordinary
        .preview(
            delegation.admin.id,
            tenant,
            local_root,
            &bytes,
            Encoding::Json,
        )
        .await
        .unwrap();
    assert!(
        refused.refusals.iter().any(|refusal| {
            refusal.code == RefusalCode::UnknownReference && refusal.message.contains(&alias)
        }),
        "{:?}",
        refused.refusals
    );
    assert!(
        fixture
            .persistence
            .address_targets(tenant, &[ChannelSlug::from(alias.clone())])
            .await
            .unwrap()
            .is_empty()
    );

    // A real directory row with that spelling in a different company must not collide.
    insert_export_collision(&db.pool, fixture.foreign.id, &alias).await;
    assert_eq!(body(get(tenant, local_root, actor).await).await.1, bytes);
    insert_export_collision(&db.pool, tenant, &alias).await;
    assert_eq!(
        get(tenant, local_root, actor).await.status(),
        StatusCode::CONFLICT
    );
    sqlx::query("DELETE FROM addresses WHERE company_id=$1 AND slug=$2 AND NOT is_primary")
        .bind(tenant)
        .bind(&alias)
        .execute(&db.pool)
        .await
        .unwrap();
    assert_eq!(body(get(tenant, local_root, actor).await).await.1, bytes);

    revoke_membership_now(&db.pool, source.as_uuid(), delegation.admin.id).await;
    assert_eq!(
        get(tenant, local_root, actor).await.status(),
        StatusCode::NOT_FOUND
    );
}

async fn insert_export_collision(pool: &sqlx::PgPool, company: Uuid, alias: &str) {
    let written = sqlx::query(
        "INSERT INTO addresses(company_id,slug,target_kind,channel_id)
         SELECT company_id,$2,'desk',channel_id FROM addresses
          WHERE company_id=$1 AND target_kind='desk' AND is_primary
          ORDER BY channel_id LIMIT 1",
    )
    .bind(company)
    .bind(alias)
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(written.rows_affected(), 1);
}
