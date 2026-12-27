use super::*;

async fn raw_standin(setup: &Setup, sandbox: Uuid) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO principals (id,company_id,kind,display_label)
        VALUES ($1,$2,'standin','Review stand-in') RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(sandbox)
    .fetch_one(setup.connection())
    .await
    .unwrap()
}

async fn principal_for(setup: &Setup, company: Uuid, user: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT principal_id FROM membership_of($1,$2)")
        .bind(user)
        .bind(company)
        .fetch_one(setup.connection())
        .await
        .unwrap()
}

#[tokio::test]
async fn sandbox_identity_maps_only_local_standins_and_source_people() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let command = setup.command(crate::entities::company::SandboxKind::Interactive);
    let (sandbox, _) = setup.persistence.create_sandbox(&command).await.unwrap();
    let (sibling, _) = setup.persistence.create_sandbox(&command).await.unwrap();
    let foreign_user = account(&setup.persistence).await;
    let foreign_company = production(&setup.persistence, foreign_user).await;
    let foreign_person = principal_for(&setup, foreign_company.id, foreign_user).await;
    let source_person = principal_for(&setup, setup.source.id, setup.owner).await;
    let standin = setup
        .persistence
        .create_standin(CompanyId::new(sandbox.id), PrincipalId::new(source_person))
        .await
        .unwrap()
        .as_uuid();
    let mapped: (Uuid, String) = sqlx::query_as(
        "SELECT source_principal_id, address::text FROM sandbox_standins WHERE company_id=$1 AND principal_id=$2",
    ).bind(sandbox.id).bind(standin).fetch_one(setup.connection()).await.unwrap();
    assert_eq!(mapped.0, source_person);
    let (local, domain) = mapped.1.split_once('@').expect("synthetic address");
    assert_eq!(local, format!("standin-{standin}"));
    assert_eq!(domain, "sandbox.invalid");
    let wrong = raw_standin(&setup, sandbox.id).await;
    let foreign_standin = raw_standin(&setup, sibling.id).await;
    let extra = setup.admin(3).await;
    let extra_source = principal_for(&setup, setup.source.id, extra).await;
    for (principal, declared_source, source_principal, expected) in [
        (
            wrong,
            setup.source.id,
            foreign_person,
            "sandbox_standins_source_principal_fk",
        ),
        (
            wrong,
            foreign_company.id,
            foreign_person,
            "sandbox_standins_lifecycle_fk",
        ),
        (
            foreign_standin,
            setup.source.id,
            extra_source,
            "sandbox_standins_principal_fk",
        ),
    ] {
        let error = sqlx::query(
            "INSERT INTO sandbox_standins
            (company_id,principal_id,source_company_id,source_principal_id) VALUES ($1,$2,$3,$4)",
        )
        .bind(sandbox.id)
        .bind(principal)
        .bind(declared_source)
        .bind(source_principal)
        .execute(setup.connection())
        .await
        .unwrap_err();
        assert_eq!(constraint(&error), Some(expected), "{error}");
    }
    let after_refusals: (Uuid, Uuid) = sqlx::query_as(
        "SELECT principal_id,source_principal_id FROM sandbox_standins WHERE company_id=$1",
    )
    .bind(sandbox.id)
    .fetch_one(setup.connection())
    .await
    .unwrap();
    assert_eq!(after_refusals, (standin, source_person));
    let root = root_on(
        &mut *setup.connection().acquire().await.unwrap(),
        CompanyId::new(sandbox.id),
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO department_members(company_id,department_id,principal_id,access_level)
        VALUES ($1,$2,$3,9)",
    )
    .bind(sandbox.id)
    .bind(root.as_uuid())
    .bind(standin)
    .execute(setup.connection())
    .await
    .unwrap();
    for role in ["reviewer", "admin"] {
        sqlx::query(
            "INSERT INTO department_roles(company_id,department_id,principal_id,role)
            VALUES ($1,$2,$3,$4)",
        )
        .bind(sandbox.id)
        .bind(root.as_uuid())
        .bind(standin)
        .bind(role)
        .execute(setup.connection())
        .await
        .unwrap();
    }
    let owner = sqlx::query(
        "INSERT INTO department_roles(company_id,department_id,principal_id,role)
        VALUES ($1,$2,$3,'owner')",
    )
    .bind(sandbox.id)
    .bind(root.as_uuid())
    .bind(standin)
    .execute(setup.connection())
    .await
    .unwrap_err();
    assert_eq!(constraint(&owner), Some("department_roles_root_only"));
    let notification: bool =
        sqlx::query_scalar("SELECT notification_principal_can_view($1,NULL,$2)")
            .bind(sandbox.id)
            .bind(standin)
            .fetch_one(setup.connection())
            .await
            .unwrap();
    assert!(!notification);
    let production_error = sqlx::query(
        "INSERT INTO principals(id,company_id,kind,display_label)
        VALUES ($1,$2,'standin','Invalid')",
    )
    .bind(Uuid::new_v4())
    .bind(setup.source.id)
    .execute(setup.connection())
    .await
    .unwrap_err();
    assert_eq!(
        constraint(&production_error),
        Some("principals_standin_tenant")
    );
}

#[tokio::test]
async fn sandbox_quota_same_source_competing_creators_leave_one_winner() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let mut command = setup.command(crate::entities::company::SandboxKind::Interactive);
    for _ in 1..command.kind.per_source_limit() {
        setup.persistence.create_sandbox(&command).await.unwrap();
    }
    let (first, second) = tokio::join!(
        setup.persistence.create_sandbox(&command),
        setup.persistence.create_sandbox(&command)
    );
    let results = [first, second];
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, Err(AppError::Conflict(_))))
            .count(),
        1
    );
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM companies WHERE source_company_id=$1")
            .bind(setup.source.id)
            .fetch_one(setup.connection())
            .await
            .unwrap();
    assert_eq!(count, command.kind.per_source_limit());
    command.kind = crate::entities::company::SandboxKind::Attempt;
    command.ttl = chrono::Duration::hours(2);
    assert!(matches!(
        setup.persistence.create_sandbox(&command).await,
        Err(AppError::BadRequest(_))
    ));
    command.ttl = chrono::Duration::hours(1);
    assert!(setup.persistence.create_sandbox(&command).await.is_ok());
}

#[tokio::test]
async fn sandbox_quota_competing_sources_share_the_deployment_limit() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let mut command = setup.command(crate::entities::company::SandboxKind::Interactive);
    let mut expected = 0;
    while expected < GLOBAL_SANDBOX_LIMIT - 1 {
        let source = production(&setup.persistence, setup.owner).await;
        command.source = CompanyId::new(source.id);
        for _ in 0..command
            .kind
            .per_source_limit()
            .min(GLOBAL_SANDBOX_LIMIT - 1 - expected)
        {
            setup.persistence.create_sandbox(&command).await.unwrap();
            expected += 1;
        }
    }
    let first = setup.command(crate::entities::company::SandboxKind::Attempt);
    let another = production(&setup.persistence, setup.owner).await;
    let second = CreateSandbox {
        source: CompanyId::new(another.id),
        ..setup.command(crate::entities::company::SandboxKind::Attempt)
    };
    let (first, second) = tokio::join!(
        setup.persistence.create_sandbox(&first),
        setup.persistence.create_sandbox(&second)
    );
    let results = [first, second];
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    assert_eq!(
        results
            .iter()
            .filter(|result| matches!(result, Err(AppError::Conflict(_))))
            .count(),
        1
    );
    let sandbox_count: i64 = sqlx::query_scalar("SELECT count(*) FROM sandbox_companies")
        .fetch_one(setup.connection())
        .await
        .unwrap();
    assert_eq!(sandbox_count, GLOBAL_SANDBOX_LIMIT);
}

#[tokio::test]
async fn sandbox_identity_original_witness_survives_replacement_retirement_and_source_principal_deletion()
 {
    use crate::entities::company::SandboxKind;
    use crate::use_cases::company_invite::CompanyInviteUseCases;
    let Some(setup) = Setup::new().await else {
        return;
    };
    let source_user = setup.admin(3).await;
    let original = principal_for(&setup, setup.source.id, source_user).await;
    let alternate = principal_for(&setup, setup.source.id, setup.owner).await;
    let (sandbox, _) = setup
        .persistence
        .create_sandbox(&setup.command(SandboxKind::Interactive))
        .await
        .unwrap();
    let standin = setup
        .persistence
        .create_standin(CompanyId::new(sandbox.id), PrincipalId::new(original))
        .await
        .unwrap()
        .as_uuid();
    let mut tx = setup.connection().begin().await.unwrap();
    sqlx::query("DELETE FROM sandbox_standins WHERE company_id=$1 AND principal_id=$2")
        .bind(sandbox.id)
        .bind(standin)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO sandbox_standins (company_id,principal_id,source_company_id,source_principal_id)
                 VALUES ($1,$2,$3,$4)")
        .bind(sandbox.id).bind(standin).bind(setup.source.id).bind(alternate).execute(&mut *tx).await.unwrap();
    let error = sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *tx)
        .await
        .unwrap_err();
    assert_eq!(constraint(&error), Some("sandbox_standins_removal"));
    tx.rollback().await.unwrap();

    let read = || {
        sqlx::query_as::<_, (Uuid, Option<Uuid>)>(
        "SELECT source_principal_id,live_source_principal_id FROM sandbox_standins WHERE company_id=$1 AND principal_id=$2",
    ).bind(sandbox.id).bind(standin).fetch_one(setup.connection())
    };
    assert_eq!(read().await.unwrap(), (original, Some(original)));
    let clear = sqlx::query(
        "UPDATE sandbox_standins SET live_source_principal_id=NULL WHERE company_id=$1",
    )
    .bind(sandbox.id)
    .execute(setup.connection())
    .await
    .unwrap_err();
    assert_eq!(constraint(&clear), Some("sandbox_standins_identity"));

    let invites = CompanyInviteUseCases::new(setup.persistence.clone(), setup.persistence.clone());
    invites
        .remove_company_team_member(setup.owner, setup.source.id, source_user)
        .await
        .unwrap();
    let kind: String = sqlx::query_scalar("SELECT kind FROM principals WHERE id=$1")
        .bind(original)
        .fetch_one(setup.connection())
        .await
        .unwrap();
    assert_eq!(kind, "external");
    assert_eq!(read().await.unwrap(), (original, Some(original)));
    sqlx::query("DELETE FROM principals WHERE id=$1")
        .bind(original)
        .execute(setup.connection())
        .await
        .unwrap();
    assert_eq!(read().await.unwrap(), (original, None));
    setup.persistence.delete(sandbox.id).await.unwrap();
    assert!(matches!(read().await, Err(sqlx::Error::RowNotFound)));
}

#[tokio::test]
async fn sandbox_quota_attempts_compete_for_eighth_slot_and_bound_ttl() {
    use crate::entities::company::SandboxKind;
    let Some(setup) = Setup::new().await else {
        return;
    };
    let mut attempt = setup.command(SandboxKind::Attempt);
    attempt.ttl = chrono::Duration::hours(1);
    for _ in 1..attempt.kind.per_source_limit() {
        setup.persistence.create_sandbox(&attempt).await.unwrap();
    }
    let (left, right) = tokio::join!(
        setup.persistence.create_sandbox(&attempt),
        setup.persistence.create_sandbox(&attempt)
    );
    assert_eq!(
        [&left, &right]
            .into_iter()
            .filter(|result| result.is_ok())
            .count(),
        1
    );
    assert_eq!(
        [&left, &right]
            .into_iter()
            .filter(|result| matches!(result, Err(AppError::Conflict(_))))
            .count(),
        1
    );
    let actual: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sandbox_companies AS sandbox
         JOIN companies AS company ON company.id=sandbox.company_id
         WHERE sandbox.source_company_id=$1 AND sandbox.kind='eval_attempt'",
    )
    .bind(setup.source.id)
    .fetch_one(setup.connection())
    .await
    .unwrap();
    assert_eq!(actual, 8);

    let mut interactive = setup.command(SandboxKind::Interactive);
    interactive.ttl = chrono::Duration::days(7) + chrono::Duration::milliseconds(1);
    assert!(matches!(
        setup.persistence.create_sandbox(&interactive).await,
        Err(AppError::BadRequest(_))
    ));
    interactive.ttl = chrono::Duration::days(7);
    assert!(setup.persistence.create_sandbox(&interactive).await.is_ok());
}

#[tokio::test]
async fn sandbox_identity_standin_cannot_authenticate_or_be_invited_as_a_real_member() {
    use crate::use_cases::{
        company_invite::{CompanyInviteUseCases, CreateCompanyInvite},
        user::UserUseCases,
    };
    let Some(setup) = Setup::new().await else {
        return;
    };
    let users = UserUseCases::new(
        Arc::new(crate::infra::argon2_password_hasher()),
        setup.persistence.clone(),
        "sandbox-login-fixture".into(),
    );
    let password = "fixture-password-for-user".into();
    let mut account = users
        .add("real_login", "real_login@example.test", &password, None)
        .await
        .unwrap();
    assert_eq!(
        users
            .login(&account.email, &password, None, None)
            .await
            .unwrap()
            .id,
        account.id
    );
    let command = setup.command(crate::entities::company::SandboxKind::Interactive);
    let (sandbox, _) = setup.persistence.create_sandbox(&command).await.unwrap();
    let original = principal_for(&setup, setup.source.id, setup.owner).await;
    let standin = setup
        .persistence
        .create_standin(CompanyId::new(sandbox.id), PrincipalId::new(original))
        .await
        .unwrap();
    let address: String = sqlx::query_scalar(
        "SELECT address::text FROM sandbox_standins WHERE company_id=$1 AND principal_id=$2",
    )
    .bind(sandbox.id)
    .bind(standin.as_uuid())
    .fetch_one(setup.connection())
    .await
    .unwrap();
    assert!(matches!(
        users.login(&address, &password, None, None).await,
        Err(AppError::InvalidCredentials)
    ));
    sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=$1")
        .bind(sandbox.id)
        .execute(setup.connection())
        .await
        .unwrap();
    let invites = CompanyInviteUseCases::new(setup.persistence.clone(), setup.persistence.clone());
    let mut invite = CreateCompanyInvite {
        actor_id: setup.owner,
        company_id: sandbox.id,
        email: address.into(),
        role: CompanyAccessRole::Member,
        access_level: AccessLevel::PUBLIC,
    };
    assert!(matches!(
        invites.create_company_invite(invite.clone()).await,
        Err(AppError::NotFound(_))
    ));
    invite.email = account.email.clone().into();
    assert!(matches!(
        invites.create_company_invite(invite.clone()).await,
        Err(AppError::NotFound(_))
    ));
    invite.company_id = setup.source.id;
    let created = invites.create_company_invite(invite).await.unwrap();
    sqlx::query("UPDATE users SET email_verified_at=clock_timestamp() WHERE id=$1")
        .bind(account.id)
        .execute(setup.connection())
        .await
        .unwrap();
    account = users.get_user_by_id(account.id).await.unwrap().unwrap();
    let visible = invites.list_user_invites(&account).await.unwrap();
    assert_eq!(
        visible.iter().map(|invite| invite.id).collect::<Vec<_>>(),
        [created.id]
    );
    assert_eq!(visible[0].company_id, setup.source.id);
}

#[tokio::test]
async fn sandbox_identity_concurrent_retirement_fences_a_new_standin_mapping() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let user = setup.admin(3).await;
    let original = principal_for(&setup, setup.source.id, user).await;
    let command = setup.command(crate::entities::company::SandboxKind::Interactive);
    let (sandbox, _) = setup.persistence.create_sandbox(&command).await.unwrap();
    let standin = raw_standin(&setup, sandbox.id).await;
    let mut retiring = setup.connection().begin().await.unwrap();
    sqlx::query("UPDATE principals SET kind='external',user_id=NULL WHERE company_id=$1 AND id=$2")
        .bind(setup.source.id)
        .bind(original)
        .execute(&mut *retiring)
        .await
        .unwrap();
    let retirement_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *retiring)
        .await
        .unwrap();
    let mut writer = setup.connection().acquire().await.unwrap();
    let mapping_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *writer)
        .await
        .unwrap();
    let source = setup.source.id;
    let tenant = sandbox.id;
    let attempt = tokio::spawn(async move {
        sqlx::query(
            "INSERT INTO sandbox_standins(company_id,principal_id,source_company_id,source_principal_id)
             VALUES($1,$2,$3,$4)",
        )
        .bind(tenant).bind(standin).bind(source).bind(original).execute(&mut *writer).await
    });
    let waited = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let blocked: bool = sqlx::query_scalar("SELECT $2=ANY(pg_blocking_pids($1))")
                .bind(mapping_pid)
                .bind(retirement_pid)
                .fetch_one(setup.connection())
                .await
                .unwrap();
            if blocked {
                return;
            }
            if attempt.is_finished() {
                panic!("mapping finished while person retirement was uncommitted");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(
        waited.is_ok(),
        "mapping must wait for the in-flight retirement"
    );
    retiring.commit().await.unwrap();
    let rejected = attempt.await.unwrap().unwrap_err();
    assert_eq!(constraint(&rejected), Some("sandbox_standins_kind"));
    let source_owner = principal_for(&setup, setup.source.id, setup.owner).await;
    setup
        .persistence
        .create_standin(CompanyId::new(sandbox.id), PrincipalId::new(source_owner))
        .await
        .unwrap();
}
