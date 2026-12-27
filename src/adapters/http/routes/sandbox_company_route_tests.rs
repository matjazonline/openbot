use super::*;
use crate::{
    application::ports::sandbox::{CreateSandbox, SandboxPersistence},
    entities::company::SandboxKind,
};

#[tokio::test]
async fn sandbox_identity_control_http_uses_session_and_replays_canonical_injection() {
    use crate::{
        adapters::{
            http::routes::SandboxControlHarness, persistence::test_support::create_channel,
        },
        application::ports::channel::ChannelWrite,
        entities::{department::DepartmentId, transport::PrincipalId},
    };
    use axum::http::StatusCode;

    let f = Fixture::new().await;
    let outsider = company(&f.p).await.owner;
    let original: Uuid =
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
            .bind(f.company)
            .bind(f.owner)
            .fetch_one(f.p.pool())
            .await
            .unwrap();
    let mut command = CreateSandbox {
        source: CompanyId::new(f.company),
        creator: f.owner,
        kind: SandboxKind::Interactive,
        label: "Control route fixture".into(),
        ttl: chrono::Duration::minutes(10),
        ceiling: AccessLevel::PUBLIC,
    };
    let (interactive, _) = f.p.create_sandbox(&command).await.unwrap();
    command.kind = SandboxKind::Attempt;
    let (attempt, _) = f.p.create_sandbox(&command).await.unwrap();
    let mapped =
        f.p.create_standin(CompanyId::new(interactive.id), PrincipalId::new(original))
            .await
            .unwrap();
    let root = f.p.test_root_unit(interactive.id).await;
    sqlx::query(
        "INSERT INTO department_members(company_id,department_id,principal_id,access_level)
                 VALUES ($1,$2,$3,0)",
    )
    .bind(interactive.id)
    .bind(root)
    .bind(mapped.as_uuid())
    .execute(f.p.pool())
    .await
    .unwrap();
    sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=ANY($1)")
        .bind([interactive.id, attempt.id])
        .execute(f.p.pool())
        .await
        .unwrap();
    let desk = create_channel(
        &f.p,
        interactive.id,
        ChannelWrite {
            name: "Control desk".into(),
            slug: "control-desk".into(),
            enabled: true,
            department_id: Some(DepartmentId::new(root)),
            participant_emails: Some(vec!["@public".into()]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let router = SandboxControlHarness::new(&f.p, f.s.workflow.clone());
    let submit = |company, actor, body| {
        let router = &router;
        async move {
            router
                .submit(
                    &format!("/api/companies/{company}/sandbox/inject"),
                    actor,
                    body,
                )
                .await
        }
    };
    let payload = json!({
        "desk":desk.id,"author":mapped.as_uuid(),"subject":"A local message",
        "body":"Local data only","content_level":0,"command_key":"mounted-local-command"
    });
    for (tenant, cookie, expected) in [
        (interactive.id, None, StatusCode::UNAUTHORIZED),
        (interactive.id, Some(outsider), StatusCode::NOT_FOUND),
        (attempt.id, Some(f.owner), StatusCode::NOT_FOUND),
        (f.company, Some(f.owner), StatusCode::NOT_FOUND),
    ] {
        assert_eq!(submit(tenant, cookie, payload.clone()).await.0, expected);
    }
    let mut disguised = payload.clone();
    disguised["operator_user_id"] = json!(f.owner);
    assert_eq!(
        submit(interactive.id, Some(f.owner), disguised).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (accepted, replayed) = tokio::join!(
        submit(interactive.id, Some(f.owner), payload.clone()),
        submit(interactive.id, Some(f.owner), payload.clone()),
    );
    assert_eq!(accepted.0, StatusCode::OK, "{}", accepted.1);
    assert_eq!(replayed, accepted);
    let mut changed = payload;
    changed["body"] = json!("Change the same command");
    assert_eq!(
        submit(interactive.id, Some(f.owner), changed).await.0,
        StatusCode::CONFLICT
    );
    let audit: Vec<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT message.id,message.author_principal_id,receipt.operator_user_id
           FROM messages AS message JOIN sandbox_control_receipts AS receipt
             ON receipt.company_id=message.company_id AND receipt.id=message.sandbox_control_id
          WHERE receipt.company_id=$1 AND receipt.logical_key='mounted-local-command'",
    )
    .bind(interactive.id)
    .fetch_all(f.p.pool())
    .await
    .unwrap();
    assert_eq!(audit.len(), 1);
    assert_eq!(accepted.1["message_id"], json!(audit[0].0));
    assert_eq!((audit[0].1, audit[0].2), (mapped.as_uuid(), f.owner));
}

#[tokio::test]
async fn sandbox_visibility_direct_ui_marks_only_an_operator_interactive_sandbox() {
    let f = Fixture::new().await;
    let owner = f.user();
    let mut command = CreateSandbox {
        source: CompanyId::new(f.company),
        creator: owner.id,
        kind: SandboxKind::Interactive,
        label: "Interactive sandbox".into(),
        ttl: chrono::Duration::minutes(10),
        ceiling: AccessLevel::PUBLIC,
    };
    let (interactive, _) = f.p.create_sandbox(&command).await.unwrap();
    command.kind = SandboxKind::Attempt;
    let (attempt, _) = f.p.create_sandbox(&command).await.unwrap();
    sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=ANY($1)")
        .bind([interactive.id, attempt.id])
        .execute(f.p.pool())
        .await
        .unwrap();

    let companies = crate::use_cases::company::CompanyUseCases::new(Arc::new(f.p.clone()));
    let ui = super::super::super::ui::load_readable_company;
    let (sidebar, default) = ui(&companies, f.owner, None).await.unwrap();
    assert_eq!(
        sidebar.iter().map(|company| company.id).collect::<Vec<_>>(),
        [f.company]
    );
    assert_eq!(default.unwrap().company.id, f.company);
    let (sidebar, selected) = ui(&companies, f.owner, Some(interactive.id)).await.unwrap();
    assert_eq!(
        sidebar.iter().map(|company| company.id).collect::<Vec<_>>(),
        [f.company]
    );
    assert_eq!(selected.unwrap().company.id, interactive.id);

    let digest = "d".repeat(64);
    let expiry: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
        "UPDATE sandbox_companies SET base_blueprint_digest=$2 WHERE company_id=$1 RETURNING expires_at",
    )
    .bind(interactive.id).bind(&digest).fetch_one(f.p.pool()).await.unwrap();
    let mcp_catalog = super::super::super::ui_mcp::catalog;
    let mcp_page = mcp_catalog(
        State(f.s.mcp_use_cases.clone()),
        f.user(),
        Path(interactive.id),
    )
    .await
    .unwrap();
    let page = http_catalog(State(f.s.clone()), f.user(), Path(interactive.id))
        .await
        .unwrap();
    assert!(
        page.0.contains("aria-label=\"Sandbox\""),
        "operator sees the banner"
    );
    assert!(
        page.0
            .contains(&format!("/ui/companies?company_id={}", f.company))
    );
    for document in [&page.0, &mcp_page.0] {
        assert!(document.contains("aria-label=\"Sandbox\""));
        assert!(document.contains(&format!("<code>{digest}</code>")));
        assert!(document.contains(&expiry.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)));
    }
    sqlx::query("UPDATE sandbox_companies SET base_blueprint_digest=NULL WHERE company_id=$1")
        .bind(interactive.id)
        .execute(f.p.pool())
        .await
        .unwrap();
    let undigested = http_catalog(State(f.s.clone()), f.user(), Path(interactive.id))
        .await
        .unwrap();
    assert!(undigested.0.contains("Expires <time"));
    assert!(!undigested.0.contains("Base <code>"));
    assert!(matches!(
        http_catalog(State(f.s.clone()), f.user(), Path(attempt.id)).await,
        Err(AppError::NotFound(_))
    ));
    let outsider =
        f.p.create_user(
            "sandbox-test-outsider",
            "sandbox-test-outsider@example.test",
            "hash",
        )
        .await
        .unwrap();
    assert!(matches!(
        http_catalog(
            State(f.s.clone()),
            AuthenticatedUser { id: outsider.id },
            Path(interactive.id)
        )
        .await,
        Err(AppError::NotFound(_))
    ));
    let ordinary = http_catalog(State(f.s.clone()), f.user(), Path(f.company))
        .await
        .unwrap();
    assert!(!ordinary.0.contains("aria-label=\"Sandbox\""));
    let ordinary_mcp = mcp_catalog(State(f.s.mcp_use_cases.clone()), f.user(), Path(f.company))
        .await
        .unwrap();
    assert!(!ordinary_mcp.0.contains("aria-label=\"Sandbox\""));
}

#[tokio::test]
async fn sandbox_auth_operator_cannot_replace_model_or_mcp_credentials() {
    use crate::use_cases::company::{CompanyModelConnectionWrite, CompanyUseCases};
    use crate::use_cases::integration_binding::{BindingKind, IntegrationBindings, ProposeBinding};
    let f = Fixture::new().await;
    let (sandbox, _) =
        f.p.create_sandbox(&CreateSandbox {
            source: CompanyId::new(f.company),
            creator: f.owner,
            kind: SandboxKind::Interactive,
            label: "Credential sandbox".into(),
            ttl: chrono::Duration::minutes(10),
            ceiling: AccessLevel::PUBLIC,
        })
        .await
        .unwrap();
    sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=$1")
        .bind(sandbox.id)
        .execute(f.p.pool())
        .await
        .unwrap();
    let persistence = Arc::new(PostgresPersistence::with_credential_cipher(
        f.p.pool().clone(),
        crate::adapters::persistence::credentials::CredentialCipher::for_test(),
    ));
    let company = CompanyUseCases::new(persistence.clone());
    let vault =
        crate::adapters::persistence::integration_bindings::PostgresIntegrationBindings::new(
            (*persistence).clone(),
        );
    let mcp = McpUseCases::new(
        persistence.clone(),
        persistence.clone(),
        persistence.clone(),
        Arc::new(NoNetwork),
        Arc::new(crate::application::use_cases::mcp::UnavailableMcpDiscovery),
    );
    let model = || {
        vec![CompanyModelConnectionWrite {
            provider: "openai".into(),
            api_key: Some("example-test-key".into()),
            models: vec!["gpt-4o-mini".into()],
            is_default: true,
        }]
    };
    assert!(company.managed_company(f.owner, sandbox.id).await.is_ok());
    company
        .replace_model_connections(f.owner, f.company, model())
        .await
        .unwrap();
    assert!(matches!(
        company
            .replace_model_connections(f.owner, sandbox.id, model())
            .await,
        Err(AppError::NotFound(_))
    ));
    for (tenant, is_production) in [(f.company, true), (sandbox.id, false)] {
        let connection = mcp
            .create(
                f.owner,
                tenant,
                None,
                McpConnectionWrite {
                    slug: "bearer-fixture".into(),
                    endpoint: "https://example.test/mcp".to_string().try_into().unwrap(),
                    enabled: true,
                    auth: McpAuth::Bearer,
                    discovered_tools: vec![],
                    tool_grants: vec![],
                },
            )
            .await
            .unwrap();
        let replacement = mcp
            .replace_token(f.owner, &connection, Some("example-test-token".into()))
            .await;
        let stored = mcp.get(f.owner, tenant, connection.id).await.unwrap();
        let proposal = vault
            .propose(
                f.owner,
                ProposeBinding {
                    company: tenant,
                    connection: connection.id,
                    expected_revision: stored.revision,
                    app: crate::domain::integrations::AppId::parse("static-bearer").unwrap(),
                    kind: BindingKind::Mcp,
                },
            )
            .await;
        if is_production {
            assert_eq!(replacement.unwrap(), connection.revision + 1);
            assert!(stored.secret_set);
            assert!(proposal.is_ok());
        } else {
            assert!(matches!(replacement, Err(AppError::NotFound(_))));
            assert_eq!(stored.revision, connection.revision);
            assert!(!stored.secret_set);
            assert!(matches!(proposal, Err(AppError::NotFound(_))));
        }
    }
    let models: Vec<Uuid> = sqlx::query_scalar(
        "SELECT company_id FROM company_model_connections WHERE company_id=ANY($1)",
    )
    .bind([f.company, sandbox.id])
    .fetch_all(f.p.pool())
    .await
    .unwrap();
    assert_eq!(models, [f.company]);
}
