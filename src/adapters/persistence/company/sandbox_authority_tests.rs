use super::*;
use crate::{
    application::ports::{
        account_deletion::HostAccountDeletion, participant::PrincipalAccessPersistence,
    },
    entities::company::SandboxKind,
};

async fn person(setup: &Setup, company: Uuid, user: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
        .bind(company)
        .bind(user)
        .fetch_one(setup.connection())
        .await
        .unwrap()
}

async fn demote(setup: &Setup, admin: Uuid) {
    let source_principal = person(setup, setup.source.id, admin).await;
    sqlx::query(
        "DELETE FROM department_roles WHERE company_id=$1 AND principal_id=$2 AND role='admin'",
    )
    .bind(setup.source.id)
    .bind(source_principal)
    .execute(setup.connection())
    .await
    .unwrap();
}

async fn direct_checks(
    setup: &Setup,
    company: Uuid,
    actor: Uuid,
    public_agent: Uuid,
    expected: bool,
) {
    let retained = person(setup, company, actor).await;
    let target = PrincipalId::new(retained);
    let list = setup
        .persistence
        .direct_inboxes(company, actor, 20)
        .await
        .unwrap();
    assert_eq!(
        list.iter().any(|entry| entry.principal.id == target),
        expected
    );
    assert_eq!(
        setup
            .persistence
            .can_open_direct_inbox(company, target, actor)
            .await
            .unwrap(),
        expected
    );
    let paths: (bool, bool, bool, bool) = sqlx::query_as(
        "SELECT principal_direct_can_view($1,$2,$2), principal_direct_can_participate($1,$2,$2,NULL),
                notification_target_can_view($1,NULL,$2,NULL,$2),
                principal_direct_can_participate($1,$3,$2,NULL)",
    )
    .bind(company).bind(retained).bind(public_agent)
    .fetch_one(setup.connection()).await.unwrap();
    assert_eq!(paths, (expected, expected, expected, expected));
}

async fn public_agent(setup: &Setup, company: Uuid) -> Uuid {
    sqlx::query_scalar(
        "WITH agent AS (
           INSERT INTO agents (id,company_id,name,slug,created_by)
           VALUES ($1,$2,'Helper','helper','{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"System\"}') RETURNING id
         )
         INSERT INTO principals (id,company_id,kind,agent_id,display_label,open_to_public)
         SELECT $3,$2,'agent',agent.id,'Helper',true FROM agent RETURNING id",
    )
    .bind(Uuid::new_v4()).bind(company).bind(Uuid::new_v4())
    .fetch_one(setup.connection()).await.unwrap()
}

#[tokio::test]
async fn sandbox_auth_direct_resolvers_deny_retained_demoted_expired_and_attempt_owners() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let creator = setup.admin(3).await;
    let mut command = setup.command(SandboxKind::Interactive);
    command.creator = creator;
    let sandbox = setup.complete(&command).await;
    let recipient = public_agent(&setup, sandbox.id).await;
    let production_recipient = public_agent(&setup, setup.source.id).await;
    direct_checks(
        &setup,
        setup.source.id,
        setup.owner,
        production_recipient,
        true,
    )
    .await;
    direct_checks(&setup, sandbox.id, creator, recipient, true).await;
    demote(&setup, creator).await;
    direct_checks(&setup, sandbox.id, creator, recipient, false).await;

    let expiring = setup
        .complete(&setup.command(SandboxKind::Interactive))
        .await;
    let recipient = public_agent(&setup, expiring.id).await;
    direct_checks(&setup, expiring.id, setup.owner, recipient, true).await;
    sqlx::query("UPDATE sandbox_companies SET expires_at=clock_timestamp()+interval '10 milliseconds' WHERE company_id=$1")
        .bind(expiring.id).execute(setup.connection()).await.unwrap();
    sqlx::query("SELECT pg_sleep(0.02)")
        .execute(setup.connection())
        .await
        .unwrap();
    direct_checks(&setup, expiring.id, setup.owner, recipient, false).await;
    assert!(matches!(
        setup
            .company()
            .readable_company(setup.owner, expiring.id)
            .await,
        Err(AppError::NotFound(_))
    ));

    let deleting = setup
        .complete(&setup.command(SandboxKind::Interactive))
        .await;
    let recipient = public_agent(&setup, deleting.id).await;
    sqlx::query("UPDATE sandbox_companies SET status='deleting' WHERE company_id=$1")
        .bind(deleting.id)
        .execute(setup.connection())
        .await
        .unwrap();
    direct_checks(&setup, deleting.id, setup.owner, recipient, false).await;

    let attempt = setup.complete(&setup.command(SandboxKind::Attempt)).await;
    let recipient = public_agent(&setup, attempt.id).await;
    direct_checks(&setup, attempt.id, setup.owner, recipient, false).await;
}

#[tokio::test]
async fn sandbox_model_host_account_deletion_keeps_demoted_creators_retained_tenant() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let creator = setup.admin(3).await;
    let owned_production = production(&setup.persistence, creator).await;
    let mut command = setup.command(SandboxKind::Interactive);
    command.creator = creator;
    let sandbox = setup.complete(&command).await;
    let lock = Uuid::new_v4();
    sqlx::query("UPDATE sandbox_companies SET locked_by_eval_run_id=$2 WHERE company_id=$1")
        .bind(sandbox.id)
        .bind(lock)
        .execute(setup.connection())
        .await
        .unwrap();
    demote(&setup, creator).await;
    assert!(matches!(
        setup.company().owned_company(creator, sandbox.id).await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        setup.persistence.delete_user_account(creator).await,
        Err(AppError::Conflict(_))
    ));
    assert!(matches!(
        setup.persistence.delete_user_account(setup.owner).await,
        Err(AppError::Conflict(_))
    ));
    let survived: (bool, bool, Uuid) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM users WHERE id=$1),
                EXISTS(SELECT 1 FROM companies WHERE id=$2 AND user_id=$1),
                locked_by_eval_run_id FROM sandbox_companies WHERE company_id=$3",
    )
    .bind(creator)
    .bind(owned_production.id)
    .bind(sandbox.id)
    .fetch_one(setup.connection())
    .await
    .unwrap();
    assert_eq!(survived, (true, true, lock));
    let ordinary = account(&setup.persistence).await;
    let tenant = production(&setup.persistence, ordinary).await;
    setup
        .persistence
        .delete_user_account(ordinary)
        .await
        .unwrap();
    assert!(
        setup
            .persistence
            .get_by_id(tenant.id)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn sandbox_model_ready_lifecycle_cannot_be_replaced_over_retained_content() {
    let Some(setup) = Setup::new().await else {
        return;
    };
    let command = setup.command(SandboxKind::Interactive);
    let sandbox = setup.complete(&command).await;
    let document: Uuid = sqlx::query_scalar(
        "INSERT INTO knowledge_documents (id,company_id,unit_id,name,access_level,content,content_sha256,uploaded_by)
         SELECT gen_random_uuid(),$1,root.id,'Retained knowledge',3,'Text',sha256(convert_to('Text','UTF8')),$2
         FROM departments AS root WHERE root.company_id=$1 AND root.is_root RETURNING id",
    )
    .bind(sandbox.id).bind(setup.owner).fetch_one(setup.connection()).await.unwrap();
    let mut tx = setup.connection().begin().await.unwrap();
    let replacement = async {
        sqlx::query("DELETE FROM sandbox_companies WHERE company_id=$1")
            .bind(sandbox.id).execute(&mut *tx).await?;
        sqlx::query(
            "INSERT INTO sandbox_companies (company_id,kind,source_company_id,created_by_user_id,
               label,access_level_ceiling,expires_at,status)
             VALUES ($1,'eval_sandbox',$2,$3,'Replacement',1,statement_timestamp()+interval '1 hour','creating')",
        )
        .bind(sandbox.id).bind(setup.source.id).bind(setup.owner).execute(&mut *tx).await?;
        sqlx::query("SET CONSTRAINTS ALL IMMEDIATE").execute(&mut *tx).await
    }.await;
    assert_eq!(
        constraint(&replacement.unwrap_err()),
        Some("sandbox_companies_lifecycle_removal")
    );
    tx.rollback().await.unwrap();

    for update in [
        "UPDATE sandbox_companies SET access_level_ceiling=1 WHERE company_id=$1",
        "UPDATE sandbox_companies SET access_level_ceiling=4 WHERE company_id=$1",
        "UPDATE sandbox_companies SET status='creating' WHERE company_id=$1",
    ] {
        let error = sqlx::query(update)
            .bind(sandbox.id)
            .execute(setup.connection())
            .await
            .unwrap_err();
        assert_eq!(
            constraint(&error),
            Some("sandbox_companies_lifecycle_update")
        );
    }
    let intact: (String, i16, i16) = sqlx::query_as(
        "SELECT lifecycle.status,lifecycle.access_level_ceiling::smallint,document.access_level::smallint
         FROM sandbox_companies AS lifecycle JOIN knowledge_documents AS document
           ON document.company_id=lifecycle.company_id
         WHERE lifecycle.company_id=$1 AND document.id=$2",
    )
    .bind(sandbox.id).bind(document).fetch_one(setup.connection()).await.unwrap();
    assert_eq!(intact, ("ready".into(), 3, 3));
}

pub(super) async fn check_skill_blueprint(
    setup: &Setup,
    sandbox: &Company,
    creator: Uuid,
    skill: Uuid,
) {
    use crate::adapters::persistence::{
        blueprint_apply::PostgresBlueprintApply, test_support::provisioning_templates,
    };
    use crate::application::blueprint::{BlueprintUseCases, Encoding};
    let blueprint = BlueprintUseCases::new(
        setup.persistence.clone(),
        setup.persistence.clone(),
        Arc::new(PostgresBlueprintApply::new(
            (*setup.persistence).clone(),
            provisioning_templates(),
        )),
        crate::use_cases::agent::SpamScanning::Available,
        provisioning_templates().blueprint(),
    );
    let root = DepartmentId::new(setup.persistence.test_root_unit(sandbox.id).await);
    let digest = check_public_blueprint_with_standin_holder(setup, &blueprint, creator).await;
    let source = format!(
        "format_version: 1\nunit:\n  slug: {}\n  skills: [{{slug: playbook, instructions: Blueprint edit.}}]\n",
        sandbox.slug
    );
    let preview = blueprint
        .preview(creator, sandbox.id, root, source.as_bytes(), Encoding::Yaml)
        .await;
    assert!(matches!(
        preview,
        Err(AppError::Forbidden(message)) if message == "Blueprints require public skill revisions."
    ));
    let apply = blueprint
        .apply(
            creator,
            sandbox.id,
            root,
            source.as_bytes(),
            Encoding::Yaml,
            digest.clone(),
            "edit-sandbox-skill".into(),
        )
        .await;
    assert!(matches!(
        apply,
        Err(AppError::Forbidden(message)) if message == "Blueprints require public skill revisions."
    ));
    let current: (i16, String, i64) = sqlx::query_as(
        "SELECT revision.access_level::smallint,revision.instructions,
           (SELECT count(*) FROM skill_revisions WHERE skill_id=skill.id)
         FROM skills AS skill
         JOIN skill_revisions AS revision ON revision.id=skill.current_revision_id WHERE skill.id=$1",
    ).bind(skill).fetch_one(setup.connection()).await.unwrap();
    assert_eq!(current, (3, "Review this request again.".into(), 2));
    demote(setup, creator).await;
    assert!(matches!(
        blueprint
            .preview(creator, sandbox.id, root, source.as_bytes(), Encoding::Yaml)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        blueprint
            .apply(
                creator,
                sandbox.id,
                root,
                source.as_bytes(),
                Encoding::Yaml,
                digest,
                "demoted-edit".into()
            )
            .await,
        Err(AppError::NotFound(_))
    ));
}

async fn check_public_blueprint_with_standin_holder(
    setup: &Setup,
    blueprint: &crate::application::blueprint::BlueprintUseCases,
    creator: Uuid,
) -> String {
    use crate::application::blueprint::Encoding;
    let original = person(setup, setup.source.id, creator).await;
    // The stand-in is mapped during creation in a separate sandbox. The same preview reader
    // sees that role holder in the root of its target.
    let mut command = setup.command(SandboxKind::Interactive);
    command.creator = creator;
    let (review_sandbox, _) = setup.persistence.create_sandbox(&command).await.unwrap();
    let mapped = setup
        .persistence
        .create_standin(
            CompanyId::new(review_sandbox.id),
            PrincipalId::new(original),
        )
        .await
        .unwrap();
    let review_root = setup.persistence.test_root_unit(review_sandbox.id).await;
    sqlx::query("INSERT INTO department_roles(company_id,department_id,principal_id,role) VALUES($1,$2,$3,'reviewer')")
        .bind(review_sandbox.id).bind(review_root).bind(mapped.as_uuid()).execute(setup.connection()).await.unwrap();
    sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=$1")
        .bind(review_sandbox.id)
        .execute(setup.connection())
        .await
        .unwrap();
    let role_doc = format!(
        "format_version: 1\nunit:\n  slug: {}\n  charter: Review here.\n  skills:\n    - slug: public-playbook\n      name: Public playbook\n      description: Review guide\n      instructions: Review the request.\n",
        review_sandbox.slug
    );
    let result = blueprint
        .preview(
            creator,
            review_sandbox.id,
            DepartmentId::new(review_root),
            role_doc.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert!(result.refusals.is_empty());
    let digest = result.plan_digest.unwrap();
    blueprint
        .apply(
            creator,
            review_sandbox.id,
            DepartmentId::new(review_root),
            role_doc.as_bytes(),
            Encoding::Yaml,
            digest.clone(),
            "apply-public-sandbox-blueprint".into(),
        )
        .await
        .unwrap()
        .unwrap();
    let level: i16 = sqlx::query_scalar(
        "SELECT revision.access_level::smallint FROM skills AS skill
         JOIN skill_revisions AS revision ON revision.id=skill.current_revision_id
         WHERE skill.company_id=$1 AND skill.slug='public-playbook'",
    )
    .bind(review_sandbox.id)
    .fetch_one(setup.connection())
    .await
    .unwrap();
    assert_eq!(level, 0);
    digest
}

pub(super) async fn management_targets(setup: &Setup, company: Uuid) -> [ManagementTarget; 6] {
    let root = DepartmentId::new(setup.persistence.test_root_unit(company).await);
    let agent = public_agent(setup, company).await;
    let agent_id: Uuid = sqlx::query_scalar("SELECT agent_id FROM principals WHERE id=$1")
        .bind(agent)
        .fetch_one(setup.connection())
        .await
        .unwrap();
    let workflow: Uuid = sqlx::query_scalar(
        "INSERT INTO workflow_definitions (company_id,id,managing_department_id,revision,title,description,source)
         VALUES ($1,gen_random_uuid(),$2,1,'Sandbox definition','','{}') RETURNING id",
    ).bind(company).bind(root.as_uuid()).fetch_one(setup.connection()).await.unwrap();
    let workflow = crate::domain::workflow::WorkflowId::new(workflow);
    assert_eq!(
        setup
            .persistence
            .default_resource_unit(setup.owner, CompanyId::new(company))
            .await
            .unwrap(),
        Some(root)
    );
    assert!(
        setup
            .persistence
            .managed_unit_choices(
                setup.owner,
                CompanyId::new(company),
                crate::entities::department::ArchivedUnits::Include
            )
            .await
            .unwrap()
            .iter()
            .any(|choice| choice.id == root),
    );
    [
        ManagementTarget::AnyUnit,
        ManagementTarget::Root,
        ManagementTarget::Unit(root),
        ManagementTarget::Agent(crate::entities::agent_capability::AgentId::new(agent_id)),
        ManagementTarget::DefinitionCreation(workflow),
        ManagementTarget::Definition(workflow),
    ]
}
