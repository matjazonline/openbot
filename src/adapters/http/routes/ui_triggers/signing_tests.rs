//! Finding 03 #4 and #14 through the trigger pages: a Stripe trigger starts paused with no
//! minted secret and activates once the operator sets the secret Stripe issued, and a Generic
//! trigger's configuration is authored in the create form and checked there.

use super::*;

#[tokio::test]
async fn stripe_triggers_wait_for_their_secret_and_generic_config_is_checked() {
    let Some(db) = own_database().await else {
        return;
    };
    let p =
        PostgresPersistence::with_credential_cipher(db.pool.clone(), CredentialCipher::for_test());
    let mut cfg = AppConfig::for_test();
    cfg.app_domain_name = "localhost:3000".into();
    let config = Arc::new(cfg);
    let sessions = Arc::new(SessionAuthority::new(&config, Arc::new(p.clone())));
    let workflow = WorkflowServices::for_triggers_test(
        p.clone(),
        HttpDestinationPolicy::default(),
        Arc::new(StubMcp),
    );
    let app = make_app(&p, sessions.clone(), config, workflow).await;
    let owner = seed_user(&p, "sig_owner", "sig-owner@example.test").await;
    let company = CompanyPersistence::create(
        &p,
        owner.id,
        CompanyWrite {
            name: "Signing Corp".into(),
            slug: format!("sig-{}", Uuid::new_v4().simple()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let version = publish(&p, company.id, owner.id, source(None)).await;
    let binding = bind(
        &p,
        company.id,
        owner.id,
        version,
        RelatedAssociation::Company,
        None,
    )
    .await;
    let cookie = sessions.cookie(&owner).await.unwrap().value().to_owned();
    let post = |path: String, body: String| {
        let app = app.clone();
        let cookie = cookie.clone();
        async move {
            app.oneshot(http_req(
                "POST",
                &path,
                &cookie,
                &body,
                Some("http://localhost:3000"),
            ))
            .await
            .unwrap()
        }
    };
    let create = |fields: String| {
        post(
            format!("/ui/triggers/webhooks?company_id={}", company.id),
            format!(
                "workflow_binding_id={}&max_runs_per_minute=60&{fields}",
                binding.as_uuid()
            ),
        )
    };
    let trigger_row = |slug: &'static str| {
        let pool = db.pool.clone();
        async move {
            sqlx::query_as::<_, (Uuid, String, bool, serde_json::Value)>(
                "SELECT id, status, encrypted_primary_secret IS NOT NULL, verifier_config \
                   FROM workflow_webhook_triggers WHERE company_id = $1 AND slug = $2",
            )
            .bind(company.id)
            .bind(slug)
            .fetch_optional(&pool)
            .await
            .unwrap()
        }
    };

    // A Stripe trigger is created paused, with no reveal and no rotation, only the form for
    // the provider's secret, which htmx keeps out of its history cache.
    let created = create("slug=pay-stripe&verifier_kind=stripe_v1".into()).await;
    assert_eq!(created.status(), StatusCode::OK);
    let html = response_text(created).await;
    assert!(!html.contains("webhook-secret-reveal"), "{html}");
    assert!(!html.contains("/rotate?"), "{html}");
    assert!(
        html.contains(r#"<form id="webhook-set-secret" method="post" hx-history="false""#),
        "{html}"
    );
    let (stripe, status, has_secret, _) = trigger_row("pay-stripe").await.unwrap();
    assert_eq!((status.as_str(), has_secret), ("paused", false));

    let path = |action: &str| {
        format!(
            "/ui/triggers/webhooks/{stripe}/{action}?company_id={}",
            company.id
        )
    };
    let rotated = post(path("rotate"), "grace_hours=0".into()).await;
    assert_eq!(rotated.status(), StatusCode::BAD_REQUEST);
    let activated = post(path("toggle"), "action=activate".into()).await;
    assert_eq!(activated.status(), StatusCode::BAD_REQUEST);

    // A refused secret is explained in the pane and never echoed back.
    let refused = post(
        path("secret"),
        "secret=sk_live_notastripesecret12&grace_hours=0".into(),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::OK);
    let html = response_text(refused).await;
    assert!(html.contains("start with whsec_"), "{html}");
    assert!(!html.contains("sk_live_notastripesecret12"));

    // The pasted secret is trimmed and set; the trigger can then be activated.
    let set = post(
        path("secret"),
        "secret=%20whsec_StripeIssuedSecret0123456789%0A&grace_hours=0".into(),
    )
    .await;
    assert_eq!(set.status(), StatusCode::OK);
    assert_eq!(
        set.headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let html = response_text(set).await;
    assert!(html.contains("Signing secret saved"), "{html}");
    assert!(!html.contains("StripeIssuedSecret"));
    let activated = post(path("toggle"), "action=activate".into()).await;
    assert_eq!(activated.status(), StatusCode::OK);
    let (_, status, has_secret, _) = trigger_row("pay-stripe").await.unwrap();
    assert_eq!((status.as_str(), has_secret), ("active", true));

    // A Generic trigger needs a signature header, and stores what its verifier reads.
    let missing = create("slug=gen-missing&verifier_kind=generic_hmac_sha256".into()).await;
    assert_eq!(missing.status(), StatusCode::OK);
    let html = response_text(missing).await;
    assert!(
        html.contains("Invalid Generic HMAC settings: `signature_header` is required"),
        "{html}"
    );
    assert!(trigger_row("gen-missing").await.is_none());

    let generic = create(
        "slug=gen-ok&verifier_kind=generic_hmac_sha256&generic_signature_header=X-Sig\
         &generic_signature_prefix=sha256%3D&generic_encoding=hex&generic_timestamp_header=\
         &generic_tolerance_seconds=120"
            .into(),
    )
    .await;
    assert_eq!(generic.status(), StatusCode::OK);
    assert!(
        response_text(generic)
            .await
            .contains("webhook-secret-reveal")
    );
    let (_, status, has_secret, config) = trigger_row("gen-ok").await.unwrap();
    assert_eq!((status.as_str(), has_secret), ("active", true));
    assert_eq!(
        config,
        json!({
            "signature_header": "x-sig",
            "signature_prefix": "sha256=",
            "encoding": "hex",
            "tolerance_seconds": 120
        })
    );
}
