use std::sync::Arc;

use super::*;
use crate::{
    adapters::persistence::test_support::{OwnDatabase, insert_root_member, own_database},
    application::ports::administration::{AdministrationPersistence, ManagementTarget},
    entities::{
        company::{CompanyKind, SandboxStatus},
        company_member::{CompanyAccessRole, CompanyMembership},
    },
    use_cases::{
        company::{CompanyPersistence, CompanyUseCases, CompanyWrite},
        skill::{SkillUseCases, SkillWrite},
    },
};

struct Setup {
    _database: OwnDatabase,
    persistence: Arc<PostgresPersistence>,
    owner: Uuid,
    source: Company,
}

impl Setup {
    async fn new() -> Option<Self> {
        let database = own_database().await?;
        let persistence = Arc::new(PostgresPersistence::new(database.pool.clone()));
        let owner = account(&persistence).await;
        let source = production(&persistence, owner).await;
        Some(Self {
            _database: database,
            persistence,
            owner,
            source,
        })
    }

    fn company(&self) -> CompanyUseCases {
        CompanyUseCases::new(self.persistence.clone())
    }

    fn connection(&self) -> &sqlx::PgPool {
        self.persistence.pool()
    }

    fn command(&self, kind: crate::entities::company::SandboxKind) -> CreateSandbox {
        CreateSandbox {
            source: CompanyId::new(self.source.id),
            creator: self.owner,
            kind,
            label: "Example sandbox".into(),
            ttl: chrono::Duration::minutes(15),
            ceiling: level(3),
        }
    }

    async fn complete(&self, command: &CreateSandbox) -> Company {
        let (company, _) = self
            .persistence
            .create_sandbox(command)
            .await
            .expect("sandbox reservation");
        sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=$1")
            .bind(company.id)
            .execute(self.connection())
            .await
            .expect("publish sandbox");
        company
    }

    async fn admin(&self, clearance: i16) -> Uuid {
        let user = account(&self.persistence).await;
        insert_root_member(
            self.connection(),
            CompanyId::new(self.source.id),
            user,
            CompanyAccessRole::Admin,
            level(clearance),
        )
        .await;
        user
    }
}

async fn account(persistence: &PostgresPersistence) -> Uuid {
    let name = format!("sandbox_{}", Uuid::new_v4().simple());
    crate::use_cases::user::UserPersistence::create_user(
        persistence,
        &name,
        &format!("{name}@example.com"),
        "hash",
    )
    .await
    .expect("user")
    .id
}

async fn production(persistence: &PostgresPersistence, owner: Uuid) -> Company {
    persistence
        .create(
            owner,
            CompanyWrite {
                name: "Production".into(),
                slug: format!("production-{}", Uuid::new_v4().simple()),
                ..Default::default()
            },
        )
        .await
        .expect("production company")
}

fn level(number: i16) -> AccessLevel {
    AccessLevel::try_from(number).expect("fixture level")
}

fn constraint(error: &sqlx::Error) -> Option<&str> {
    error
        .as_database_error()
        .and_then(|database| database.constraint())
}

#[tokio::test]
async fn sandbox_credential_wall_keyless_stubs_and_runtime_resolvers() {
    use crate::{
        adapters::persistence::credentials::CredentialCipher,
        app_error::{ExecutionFailure, SandboxFailure},
        application::{
            local_agents::{LocalMachineStore, PairingCode, PairingCreate},
            workflow::webhook_trigger::WebhookSecretManager,
        },
        domain::{local_agents::PairingId, workflow::WebhookTriggerId},
        entities::{
            company::SandboxKind,
            company_resend_api::CompanyResendApiIntegrationWrite,
            value_objects::{AuthservId, ModelProvider},
        },
        use_cases::{
            company::CompanyModelConnectionWrite,
            company_resend_api::{CompanyResendApiAccounts, CompanyResendApiIntegrationStore},
            mcp::McpCredentialPersistence,
        },
    };
    use secrecy::ExposeSecret;

    let Some(setup) = Setup::new().await else {
        return;
    };
    let live = PostgresPersistence::with_credential_cipher(
        setup.connection().clone(),
        CredentialCipher::for_test(),
    );
    let provider = ModelProvider::canonical("openai");
    let pairing = |company_id| PairingCreate {
        id: PairingId::new(Uuid::new_v4()).unwrap(),
        company_id,
        actor_id: setup.owner,
        code_hash: PairingCode::generate().unwrap().verifier(),
        replace_machine: None,
    };
    live.create_pairing(pairing(setup.source.id)).await.unwrap();
    assert_eq!(
        live.model_api_key(setup.source.id, &provider)
            .await
            .unwrap(),
        None
    );
    assert!(
        live.account_credentials(setup.source.id)
            .await
            .unwrap()
            .is_none()
    );
    live.replace_model_connections_for_user(
        setup.owner,
        setup.source.id,
        vec![
            CompanyModelConnectionWrite::new(
                "openai",
                Some("fixture-model-key".into()),
                vec!["fixture-model".into()],
                true,
            )
            .unwrap(),
        ],
    )
    .await
    .unwrap();
    let mail_account = live
        .upsert_integration_for_user(
            setup.owner,
            setup.source.id,
            CompanyResendApiIntegrationWrite {
                api_key: Some("fixture-mail-key".into()),
                signing_secret: Some("fixture-signing-secret".into()),
                authserv_id: AuthservId::from("resend.com"),
                enabled: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        live.model_api_key(setup.source.id, &provider)
            .await
            .unwrap()
            .as_deref(),
        Some("fixture-model-key")
    );
    assert_eq!(
        live.account_credentials(setup.source.id)
            .await
            .unwrap()
            .unwrap()
            .api_key
            .expose_secret(),
        "fixture-mail-key"
    );
    assert_eq!(
        live.inbound_credentials(&mail_account.webhook_token)
            .await
            .unwrap()
            .unwrap()
            .company_id,
        setup.source.id
    );
    for (statement, expected) in [
        ("INSERT INTO workflow_http_connections(company_id,id,unit_id,slug,origin,bearer,sandbox_integration_stub)
            SELECT company_id,gen_random_uuid(),id,'invalid','https://fixture.example.test',false,true
              FROM departments WHERE company_id=$1 AND is_root", "sandbox_integration_stub_scope"),
        ("INSERT INTO company_mcp_connections(company_id,id,unit_id,slug,endpoint_url,auth_type,sandbox_integration_stub)
            SELECT company_id,gen_random_uuid(),id,'invalid','https://fixture.example.test/mcp','none',true
              FROM departments WHERE company_id=$1 AND is_root", "sandbox_integration_stub_scope"),
    ] {
        let error = sqlx::query(statement).bind(setup.source.id).execute(setup.connection()).await.unwrap_err();
        assert_eq!(constraint(&error), Some(expected), "{statement}");
    }

    for kind in [SandboxKind::Interactive, SandboxKind::Attempt] {
        let sandbox = setup.complete(&setup.command(kind)).await;
        let p = &setup.persistence;
        let is_refusal = |error| {
            matches!(
                error,
                AppError::Execution(ExecutionFailure::Sandbox(SandboxFailure::CredentialRefused))
            )
        };
        assert!(is_refusal(
            p.model_api_key(sandbox.id, &provider).await.unwrap_err()
        ));
        assert!(is_refusal(
            p.mcp_token(sandbox.id, Uuid::new_v4(), 1)
                .await
                .unwrap_err()
        ));
        assert!(is_refusal(
            p.account_credentials(sandbox.id).await.unwrap_err()
        ));
        let Err(refusal) = live.create_pairing(pairing(sandbox.id)).await else {
            panic!("a sandbox cannot reserve a pairing credential");
        };
        assert!(is_refusal(refusal));
        assert!(is_refusal(
            live.mint_or_rotate_secret(
                CompanyId::new(sandbox.id),
                WebhookTriggerId::new(Uuid::new_v4()),
                std::time::Duration::from_secs(60),
            )
            .await
            .unwrap_err()
        ));

        for (statement, expected) in [
            ("INSERT INTO company_model_connections(company_id,unit_id,provider,models,api_key)
              SELECT $1,id,'openai',ARRAY['fixture-model'],'fixture-key' FROM departments WHERE company_id=$1 AND is_root",
             "sandbox_connection_kind"),
            ("INSERT INTO company_typesafe_connections(company_id,id,models,envelope)
              VALUES($1,gen_random_uuid(),ARRAY['fixture-model'],'enc:v2:fixture')",
             "sandbox_connection_kind"),
            ("INSERT INTO company_mcp_credentials(company_id,connection_id,envelope)
              VALUES($1,gen_random_uuid(),'enc:v2:fixture')", "sandbox_production_external_row"),
            ("INSERT INTO workflow_http_credentials(company_id,connection_id,envelope)
              VALUES($1,gen_random_uuid(),'enc:v2:fixture')", "sandbox_production_external_row"),
            ("INSERT INTO local_pairings(id,company_id,code_hash,expires_at)
              VALUES(gen_random_uuid(),$1,decode(repeat('00',32),'hex'),clock_timestamp()+interval '60 seconds')",
             "sandbox_production_external_row"),
            ("INSERT INTO company_resend_api_integrations(company_id,webhook_token,api_key,signing_secret,authserv_id)
              VALUES($1,repeat('a',32),'enc:v2:1:a:b:c:d','enc:v2:1:a:b:c:d','resend.com')",
             "sandbox_production_external_row"),
            ("INSERT INTO workflow_http_connections(company_id,id,unit_id,slug,origin,bearer,
                  integration_account_id,integration_grant_id,integration_authorization,integration_grant_revision)
                SELECT company_id,gen_random_uuid(),id,'invalid','https://fixture.example.test',false,
                       gen_random_uuid(),gen_random_uuid(),1,1 FROM departments WHERE company_id=$1 AND is_root",
             "sandbox_integration_stub_scope"),
            ("INSERT INTO company_mcp_connections(company_id,id,unit_id,slug,endpoint_url,auth_type,
                  integration_account_id,integration_grant_id,integration_authorization,integration_grant_revision)
                SELECT company_id,gen_random_uuid(),id,'invalid','https://fixture.example.test/mcp','integration',
                       gen_random_uuid(),gen_random_uuid(),1,1 FROM departments WHERE company_id=$1 AND is_root",
             "sandbox_integration_stub_scope"),
        ] {
            let error = sqlx::query(statement).bind(sandbox.id).execute(setup.connection()).await.unwrap_err();
            assert_eq!(constraint(&error), Some(expected), "{statement}");
        }
        sqlx::query("INSERT INTO company_model_connections(company_id,unit_id,provider,models,sandbox_stub)
            SELECT $1,id,'openai',ARRAY['fixture-model'],true FROM departments WHERE company_id=$1 AND is_root")
            .bind(sandbox.id).execute(setup.connection()).await.unwrap();
        sqlx::query(
            "INSERT INTO company_typesafe_connections(company_id,id,models,sandbox_stub,enabled)
            VALUES($1,gen_random_uuid(),ARRAY['fixture-model'],true,false)",
        )
        .bind(sandbox.id)
        .execute(setup.connection())
        .await
        .unwrap();
        assert!(is_refusal(
            live.model_api_key(sandbox.id, &provider).await.unwrap_err()
        ));
        assert!(is_refusal(
            live.account_credentials(sandbox.id).await.unwrap_err()
        ));
    }
}

#[tokio::test]
async fn sandbox_model_enforces_kind_provenance_slug_and_root() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let command = setup.command(crate::entities::company::SandboxKind::Interactive);
    let (sandbox, lifecycle) = setup.persistence.create_sandbox(&command).await.unwrap();
    assert_eq!(lifecycle.source_company_id, command.source);
    assert_eq!(lifecycle.company_id.as_uuid(), sandbox.id);
    assert_eq!(lifecycle.status, SandboxStatus::Creating);
    assert_eq!(sandbox.kind, CompanyKind::EvalSandbox);
    assert_eq!(sandbox.source_company_id, Some(command.source));
    let loaded = setup
        .persistence
        .get_by_id(sandbox.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded, sandbox);
    let root: String =
        sqlx::query_scalar("SELECT slug::text FROM departments WHERE company_id=$1 AND is_root")
            .bind(sandbox.id)
            .fetch_one(setup.connection())
            .await
            .unwrap();
    assert_eq!(root, sandbox.slug.as_str());
    assert!(matches!(
        setup
            .company()
            .readable_company(setup.owner, sandbox.id)
            .await,
        Err(AppError::NotFound(_))
    ));

    let slug = CompanyWrite {
        name: "Invalid".into(),
        slug: "SBX-ordinary".into(),
        ..Default::default()
    };
    assert!(matches!(
        setup
            .company()
            .create_company(setup.owner, slug.clone())
            .await,
        Err(AppError::BadRequest(_))
    ));
    assert!(matches!(
        setup
            .company()
            .update_company_for_user(setup.owner, setup.source.id, slug)
            .await,
        Err(AppError::BadRequest(_))
    ));
    let cases = [
        (
            "production",
            None,
            "sbx-reserved",
            "companies_slug_reservation",
        ),
        (
            "eval_sandbox",
            None,
            "sbx-missing",
            "companies_source_shape",
        ),
        (
            "eval_attempt",
            Some(sandbox.id),
            "sbx-chain",
            "companies_production_source_fk",
        ),
        (
            "eval_sandbox",
            Some(Uuid::new_v4()),
            "sbx-foreign",
            "companies_production_source_fk",
        ),
    ];
    for (kind, source, slug, expected) in cases {
        let error = sqlx::query(
            "INSERT INTO companies (id,user_id,name,slug,kind,source_company_id)
                                 VALUES ($1,$2,'Invalid',$3,$4,$5)",
        )
        .bind(Uuid::new_v4())
        .bind(setup.owner)
        .bind(slug)
        .bind(kind)
        .bind(source)
        .execute(setup.connection())
        .await
        .unwrap_err();
        assert_eq!(constraint(&error), Some(expected), "{error}");
    }
    let error = sqlx::query("DELETE FROM sandbox_companies WHERE company_id=$1")
        .bind(sandbox.id)
        .execute(setup.connection())
        .await
        .unwrap_err();
    assert_eq!(
        constraint(&error),
        Some("sandbox_companies_lifecycle_removal")
    );
    assert!(setup.persistence.delete(setup.source.id).await.is_err());
    assert!(
        setup
            .persistence
            .get_by_id(sandbox.id)
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn sandbox_visibility_keeps_company_lists_and_attribution_production_only() {
    use crate::application::attribution::{AttributionOutbox, DeliveryResult};

    let Some(setup) = Setup::new().await else {
        return;
    };
    let interactive = setup
        .complete(&setup.command(crate::entities::company::SandboxKind::Interactive))
        .await;
    let attempt = setup
        .complete(&setup.command(crate::entities::company::SandboxKind::Attempt))
        .await;
    let stranger = account(&setup.persistence).await;
    let other = production(&setup.persistence, stranger).await;
    let accessible = setup
        .company()
        .list_accessible_companies(setup.owner)
        .await
        .unwrap();
    assert_eq!(
        accessible
            .iter()
            .map(|access| access.company.id)
            .collect::<Vec<_>>(),
        vec![setup.source.id]
    );
    assert_eq!(
        setup
            .company()
            .list_user_companies(setup.owner)
            .await
            .unwrap(),
        vec![setup.source.clone()]
    );
    assert!(
        setup
            .persistence
            .get_by_slug(interactive.slug.as_str())
            .await
            .unwrap()
            .is_none()
    );
    let catalog = setup
        .persistence
        .list_sandboxes(CompanyId::new(setup.source.id), setup.owner)
        .await
        .unwrap();
    assert_eq!(
        catalog
            .iter()
            .map(|entry| entry.company_id.as_uuid())
            .collect::<Vec<_>>(),
        vec![interactive.id]
    );
    assert!(matches!(
        setup
            .persistence
            .list_sandboxes(CompanyId::new(setup.source.id), stranger)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(
        setup
            .company()
            .readable_company(setup.owner, interactive.id)
            .await
            .is_ok()
    );
    assert!(matches!(
        setup
            .company()
            .readable_company(setup.owner, attempt.id)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        setup
            .company()
            .readable_company(stranger, interactive.id)
            .await,
        Err(AppError::NotFound(_))
    ));
    let ledger: Vec<Uuid> =
        sqlx::query_scalar("SELECT company_id FROM attribution_company_lifecycles")
            .fetch_all(setup.connection())
            .await
            .unwrap();
    assert_eq!(ledger.len(), 2);
    assert!(ledger.contains(&other.id) && ledger.contains(&setup.source.id));
    for sandbox in [interactive.id, attempt.id] {
        let denied = sqlx::query(
            "INSERT INTO attribution_company_lifecycles(company_id,version,state,changed_at)
             VALUES($1,1,'active',clock_timestamp())",
        )
        .bind(sandbox)
        .execute(setup.connection())
        .await
        .unwrap_err();
        assert_eq!(
            constraint(&denied),
            Some("attribution_lifecycle_production")
        );
    }
    let attribution = setup.persistence.as_ref();
    let claims = AttributionOutbox::claim(attribution).await.unwrap();
    assert_eq!(claims.len(), 2);
    for claim in claims {
        assert!(ledger.contains(&claim.payload.company_id));
        AttributionOutbox::complete(attribution, &claim, DeliveryResult::Delivered)
            .await
            .unwrap();
    }
    assert!(
        AttributionOutbox::claim(attribution)
            .await
            .unwrap()
            .is_empty()
    );

    use crate::application::company_load::{CompanyLoadQuery, CompanyLoadReader};
    let operating_companies = setup
        .persistence
        .company_loads(CompanyLoadQuery {
            search: None,
            limit: 20,
            offset: 0,
        })
        .await
        .unwrap();
    assert_eq!(operating_companies.len(), 2);
    assert!(
        operating_companies
            .iter()
            .all(|company| [other.id, setup.source.id].contains(&company.id))
    );
    assert!(
        setup
            .persistence
            .company_load(interactive.id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        setup
            .persistence
            .company_load(attempt.id)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn sandbox_auth_entry_revocation_and_ceiling_share_one_gate() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let departing = setup.admin(3).await;
    let demoted = setup.admin(3).await;
    let reduced = setup.admin(3).await;
    let low = setup.admin(2).await;
    let foreign = account(&setup.persistence).await;
    let sandbox = setup
        .complete(&setup.command(crate::entities::company::SandboxKind::Interactive))
        .await;
    let tenant = CompanyId::new(sandbox.id);
    let caller = setup.company();
    let targets = authority::management_targets(&setup, sandbox.id).await;
    for target in targets {
        assert!(
            caller
                .require_management(setup.owner, sandbox.id, target)
                .await
                .is_ok()
        );
    }
    let (left, right) = tokio::join!(
        caller.readable_company(departing, sandbox.id),
        caller.readable_company(departing, sandbox.id)
    );
    let left = left.unwrap();
    assert_eq!(left, right.unwrap());
    assert_eq!(left.membership, CompanyMembership::Admin);
    assert_eq!(left.access_level, level(3));
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM principals WHERE company_id=$1 AND user_id=$2")
            .bind(sandbox.id)
            .bind(departing)
            .fetch_one(setup.connection())
            .await
            .unwrap();
    assert_eq!(rows, 1);
    for user in [demoted, reduced] {
        assert!(
            caller
                .require_management(user, sandbox.id, ManagementTarget::Root)
                .await
                .is_ok()
        );
    }
    for (user, sql) in [
        (departing, "DELETE FROM department_members WHERE company_id=$1 AND root_user_id=$2"),
        (demoted, "DELETE FROM department_roles WHERE company_id=$1 AND role='admin'
                    AND principal_id=(SELECT id FROM principals WHERE company_id=$1 AND user_id=$2)"),
        (reduced, "UPDATE department_members SET access_level=2 WHERE company_id=$1 AND root_user_id=$2"),
    ] {
        if user == departing {
            sqlx::query("UPDATE principals SET kind='external',user_id=NULL WHERE company_id=$1 AND user_id=$2")
                .bind(setup.source.id).bind(user).execute(setup.connection()).await.unwrap();
        } else {
            sqlx::query(sql).bind(setup.source.id).bind(user).execute(setup.connection()).await.unwrap();
        }
    }
    for user in [departing, demoted, reduced, low, foreign] {
        assert!(matches!(
            caller.readable_company(user, sandbox.id).await,
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            caller.owned_company(user, sandbox.id).await,
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            caller.managed_company(user, sandbox.id).await,
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            caller.administered_company(user, sandbox.id).await,
            Err(AppError::NotFound(_))
        ));
        for target in targets {
            assert!(matches!(
                caller.require_management(user, sandbox.id, target).await,
                Err(AppError::NotFound(_))
            ));
        }
        assert!(
            setup
                .persistence
                .managed_units(user, tenant)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            setup
                .persistence
                .managed_unit_choices(
                    user,
                    tenant,
                    crate::entities::department::ArchivedUnits::Include
                )
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            setup
                .persistence
                .default_resource_unit(user, tenant)
                .await
                .unwrap(),
            None
        );
        let role: Option<String> = sqlx::query_scalar("SELECT any_unit_management_role($1,$2)")
            .bind(user)
            .bind(sandbox.id)
            .fetch_one(setup.connection())
            .await
            .unwrap();
        assert_eq!(role, None);
    }
    assert!(caller.owned_company(setup.owner, sandbox.id).await.is_ok());
}

#[tokio::test]
async fn sandbox_auth_creator_cannot_write_a_skill_above_the_ceiling() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let admin = setup.admin(3).await;
    let mut command = setup.command(crate::entities::company::SandboxKind::Interactive);
    command.creator = admin;
    let sandbox = setup.complete(&command).await;
    let clearance: (i16, i16) = sqlx::query_as(
        "SELECT access_level::smallint, content_access_level::smallint FROM membership_of($1,$2)",
    )
    .bind(admin)
    .bind(sandbox.id)
    .fetch_one(setup.connection())
    .await
    .unwrap();
    assert_eq!(clearance, (9, 3));
    let skills = SkillUseCases::new(
        setup.persistence.clone(),
        setup.persistence.clone(),
        setup.persistence.clone(),
    );
    let write = |requested| SkillWrite {
        slug: "playbook".into(),
        name: "Playbook".into(),
        description: "Test".into(),
        instructions: "Review this request.".into(),
        access_level: Some(level(requested)),
        files: None,
        required_tools: None,
        created_by: None,
    };
    assert!(matches!(
        skills
            .create_company(admin, sandbox.id, None, write(4))
            .await,
        Err(AppError::Forbidden(_))
    ));
    let skill = skills
        .create_company(admin, sandbox.id, None, write(3))
        .await
        .unwrap();
    assert_eq!(skill.access_level, level(3));
    let second = setup.admin(3).await;
    assert_eq!(
        setup
            .company()
            .readable_company(second, sandbox.id)
            .await
            .unwrap()
            .access_level,
        level(3)
    );
    for actor in [admin, second] {
        assert!(matches!(
            skills
                .update_company(
                    actor,
                    sandbox.id,
                    skill.id,
                    skill.current_revision_id,
                    write(4)
                )
                .await,
            Err(AppError::Forbidden(_))
        ));
    }
    let revisions: i64 =
        sqlx::query_scalar("SELECT count(*) FROM skill_revisions WHERE company_id=$1")
            .bind(sandbox.id)
            .fetch_one(setup.connection())
            .await
            .unwrap();
    assert_eq!(revisions, 1);
    assert!(
        skills
            .create_company(setup.owner, setup.source.id, None, write(4))
            .await
            .is_ok()
    );
    let error = sqlx::query(
        "INSERT INTO skill_revisions
        (id,company_id,skill_id,number,slug,access_level,name,description,instructions,created_by)
        VALUES ($1,$2,$3,2,'playbook',4,'Playbook','Test','Review','{\"actor_type\":\"system\",
            \"actor_id\":null,\"actor_name\":\"System\"}')",
    )
    .bind(Uuid::new_v4())
    .bind(sandbox.id)
    .bind(skill.id)
    .execute(setup.connection())
    .await
    .unwrap_err();
    assert_eq!(constraint(&error), Some("sandbox_content_ceiling"));
    let stored: Uuid = sqlx::query_scalar("SELECT current_revision_id FROM skills WHERE id=$1")
        .bind(skill.id)
        .fetch_one(setup.connection())
        .await
        .unwrap();
    assert_eq!(stored, skill.current_revision_id);
    let revised = skills
        .update_company(
            second,
            sandbox.id,
            skill.id,
            stored,
            SkillWrite {
                instructions: "Review this request again.".into(),
                ..write(3)
            },
        )
        .await
        .unwrap();
    assert_ne!(revised.current_revision_id, stored);
    assert_eq!(revised.access_level, level(3));
    authority::check_skill_blueprint(&setup, &sandbox, admin, revised.id).await;
}

#[tokio::test]
async fn sandbox_model_content_fence_bounds_internal_knowledge_and_messages() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let sandbox = setup
        .complete(&setup.command(crate::entities::company::SandboxKind::Interactive))
        .await;
    let mut db = setup.connection().acquire().await.unwrap();
    let root = root_on(&mut db, CompanyId::new(sandbox.id)).await.unwrap();
    let author =
        crate::adapters::persistence::participant::ensure_system_principal_on(&mut db, sandbox.id)
            .await
            .unwrap();
    for stamp in [3_i16, 4_i16] {
        let knowledge = sqlx::query(
            "INSERT INTO knowledge_documents (id,company_id,unit_id,name,access_level,content,content_sha256,uploaded_by)
             VALUES ($1,$2,$3,'Fixture',$4,'Text',sha256(convert_to('Text','UTF8')),$5)",
        )
        .bind(Uuid::new_v4()).bind(sandbox.id).bind(root.as_uuid()).bind(stamp).bind(setup.owner)
        .execute(&mut *db).await;
        let message = sqlx::query(
            "INSERT INTO messages (id,company_id,author_principal_id,subject,clean_text_body,direction,
                role,correlation_id,content_hash,audience,content_exact,access_level)
             VALUES ($1,$2,$3,'Fixture','Text','outbound','system',$4,sha256(convert_to('Text','UTF8')),
                'internal_only',true,$5)",
        )
        .bind(Uuid::new_v4()).bind(sandbox.id).bind(author.as_uuid()).bind(Uuid::new_v4()).bind(stamp)
        .execute(&mut *db).await;
        for result in [knowledge, message] {
            if stamp == 3 {
                assert_eq!(result.unwrap().rows_affected(), 1);
            } else {
                let error = result.unwrap_err();
                assert_eq!(constraint(&error), Some("sandbox_content_ceiling"));
            }
        }
    }
}

#[path = "sandbox_identity_quota_tests.rs"]
mod identity_quota;

#[path = "sandbox_authority_tests.rs"]
mod authority;
