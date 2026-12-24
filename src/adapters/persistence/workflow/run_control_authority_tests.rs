//! Plan 11 04A (`run_control_`): run control matches between application preflight and locked
//! persistence across the full role/view matrix; `authorize_company` caller classification
//! separates company administration (owner + root admin) from root management (model prices) and
//! unit-scoped control/reconciliation; SQL `workflow_escalation_agent_eligible` agrees with Rust.

use super::*;
use crate::adapters::persistence::test_support::{company_person, department_use_cases};
use crate::application::local_agents::{LocalMachineStore, PairingCodeHash, PairingCreate};
use crate::application::memory::MemorySettingsStore;
use crate::application::ports::department::{DepartmentRoleAssignment, DepartmentWrite};
use crate::application::services::model_usage::{
    ModelUsageStore, PriceRates, PriceWrite, TokenPrice, UsageScope,
};
use crate::application::thread_activity::ThreadActivityReader;
use crate::application::workflow::binding::ResourceDirectory;
use crate::application::workflow::jev::JevConnections;
use crate::application::workflow::tools::WorkflowTools;
use crate::domain::local_agents::PairingId;
use crate::entities::company_member::CompanyAccessRole;
use crate::entities::department::{DepartmentId, DepartmentRole};
use crate::entities::transport::PrincipalId;
use crate::entities::value_objects::{ModelName, ModelProvider};

async fn create_unit(
    p: &PostgresPersistence,
    owner: Uuid,
    company: Uuid,
    slug: &str,
    parent: Option<DepartmentId>,
) -> DepartmentId {
    department_use_cases(p)
        .create_department(
            owner,
            company,
            DepartmentWrite {
                name: slug.into(),
                slug: slug.into(),
                parent_id: parent,
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id
}

async fn assign_lead(
    p: &PostgresPersistence,
    owner: Uuid,
    company: Uuid,
    unit: DepartmentId,
    principal: PrincipalId,
) {
    department_use_cases(p)
        .assign_role(
            owner,
            company,
            unit,
            DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal,
                decider: false,
            },
        )
        .await
        .unwrap();
}

async fn grant_desk_view(
    p: &PostgresPersistence,
    company: Uuid,
    desk: Uuid,
    principal: PrincipalId,
) {
    sqlx::query(
        "UPDATE users SET email_verified_at = COALESCE(email_verified_at, clock_timestamp()) \
         WHERE id = (SELECT user_id FROM principals WHERE company_id = $1 AND id = $2)",
    )
    .bind(company)
    .bind(principal.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO channel_principal_grants (company_id, channel_id, principal_id, capability, provenance) \
         VALUES ($1, $2, $3, 'view', 'configured_allowlist') ON CONFLICT DO NOTHING",
    )
    .bind(company)
    .bind(desk)
    .bind(principal.as_uuid())
    .execute(p.pool())
    .await
    .unwrap();
}

async fn admit_run(
    f: &AdmissionFixture,
    association: RelatedAssociation,
    key: &str,
) -> (RunId, RunRevision) {
    let p = f.persistence();
    let company = f.binding.target.company;
    let owner = f.binding.target.actor;
    let binding_id = WorkflowBindingId::new(Uuid::new_v4());
    let target = BindingTarget {
        company,
        actor: owner,
        binding: binding_id,
    };
    let service = BindingService::new(Preflight, p.clone(), p.clone(), p.clone());
    let state = service
        .configure(ConfigureBinding {
            target,
            expected: None,
            association,
            version: f.binding.version,
            params: json!({}),
            resources: Default::default(),
            run_as: None,
            message_trigger: None,
            escalation: None,
        })
        .await
        .unwrap();
    service
        .activate(SetBindingActivity {
            target,
            expected: state.revision,
        })
        .await
        .unwrap();
    let result = WorkflowService::new(p.clone(), p.clone(), p.clone(), p.clone(), Preflight)
        .admit(AdmitWorkflowRequest {
            selection: None,
            history_session: None,
            company_id: company,
            actor: owner,
            association,
            trigger: TriggerRef::new(
                company,
                TriggerId::new(Uuid::new_v4()),
                TriggerSource::Manual,
            )
            .unwrap(),
            correlation_id: CorrelationId::new(),
            binding_id,
            idempotency_key: IdempotencyKey::parse(key).unwrap(),
            input: json!({}),
            rerun_of: None,
            delivery_policy: crate::application::workflow::DeliveryPolicy::Deliver,
            expected_binding_revision: None,
            admission_claim: None,
        })
        .await
        .unwrap();
    let run = match result {
        AdmissionResult::Created(id) => id,
        other => panic!("expected run created, got {other:?}"),
    };
    let rev = p.head(company, run).await.unwrap().unwrap().revision;
    (run, rev)
}

#[tokio::test]
async fn run_control_matrix_matches_application_preflight_and_locked_persistence() {
    let f = AdmissionFixture::new().await;
    let p = f.persistence();
    let company = f.binding.target.company;
    let owner = f.binding.target.actor;
    let root = DepartmentId::new(p.test_root_unit(company.as_uuid()).await);

    // Hierarchy: root -> top -> division -> team, plus sibling `other`.
    let top = create_unit(p, owner.user_id(), company.as_uuid(), "top", None).await;
    let division = create_unit(p, owner.user_id(), company.as_uuid(), "division", Some(top)).await;
    let team = create_unit(
        p,
        owner.user_id(),
        company.as_uuid(),
        "team",
        Some(division),
    )
    .await;
    let other = create_unit(p, owner.user_id(), company.as_uuid(), "other", None).await;

    let desk: Uuid = sqlx::query_scalar(
        "SELECT id FROM channels WHERE company_id = $1 AND department_id = $2 AND kind = 'desk' LIMIT 1",
    )
    .bind(company.as_uuid())
    .bind(team.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    let desk_assoc = RelatedAssociation::Channel(RelatedChannelId::new(desk));

    let (root_admin_no_view, _) =
        company_person(p, company.as_uuid(), CompanyAccessRole::Admin).await;
    let (root_admin_with_view, admin_view_p) =
        company_person(p, company.as_uuid(), CompanyAccessRole::Admin).await;
    grant_desk_view(p, company.as_uuid(), desk, admin_view_p).await;

    let (root_lead_with_view, root_lead_p) =
        company_person(p, company.as_uuid(), CompanyAccessRole::Member).await;
    assign_lead(p, owner.user_id(), company.as_uuid(), root, root_lead_p).await;
    grant_desk_view(p, company.as_uuid(), desk, root_lead_p).await;

    let (grandparent_no_view, gp_p) =
        company_person(p, company.as_uuid(), CompanyAccessRole::Member).await;
    assign_lead(p, owner.user_id(), company.as_uuid(), top, gp_p).await;

    let (parent_head, div_p) =
        company_person(p, company.as_uuid(), CompanyAccessRole::Member).await;
    assign_lead(p, owner.user_id(), company.as_uuid(), division, div_p).await;

    let (team_head, team_p) = company_person(p, company.as_uuid(), CompanyAccessRole::Member).await;
    assign_lead(p, owner.user_id(), company.as_uuid(), team, team_p).await;

    let (sibling_head, sib_p) =
        company_person(p, company.as_uuid(), CompanyAccessRole::Member).await;
    assign_lead(p, owner.user_id(), company.as_uuid(), other, sib_p).await;

    let (member_with_view, mem_p) =
        company_person(p, company.as_uuid(), CompanyAccessRole::Member).await;
    department_use_cases(p)
        .add_member(owner.user_id(), company.as_uuid(), team, mem_p)
        .await
        .unwrap();

    let authorizer = LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone());
    let service = WorkflowService::new(
        p.clone(),
        p.clone(),
        p.clone(),
        p.clone(),
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
    );

    let desk_cases = [
        ("owner", owner.user_id(), true),
        ("root_admin_no_view", root_admin_no_view, false),
        ("root_admin_with_view", root_admin_with_view, true),
        ("root_lead_with_view", root_lead_with_view, true),
        ("grandparent_no_view", grandparent_no_view, false),
        ("parent_head", parent_head, true),
        ("team_head", team_head, true),
        ("sibling_head", sibling_head, false),
        ("member_with_view", member_with_view, false),
    ];

    for (idx, (label, user, expected)) in desk_cases.into_iter().enumerate() {
        let actor = WorkflowActor::authenticated(user).unwrap();
        let preflight = authorizer
            .authorize(company, actor, desk_assoc, WorkflowOperation::Cancel)
            .await
            .is_ok();
        assert_eq!(preflight, expected, "desk LifecycleAuthorizer for {label}");

        // Fresh run per actor so locked persistence AND WorkflowService both test real cancellation.
        let (run_db, rev_db) = admit_run(&f, desk_assoc, &format!("desk-db-{idx}")).await;
        let db_res = p
            .cancel(CancelCommand {
                company_id: company,
                run_id: run_db,
                actor,
                command_key: IdempotencyKey::parse(format!("db-cancel-{idx}")).unwrap(),
                expected_revision: rev_db,
            })
            .await;
        assert_eq!(
            db_res.is_ok(),
            expected,
            "desk locked controls::cancel for {label}: {db_res:?}"
        );
        if !expected {
            assert!(matches!(db_res, Err(AppError::NotFound(_))));
        }

        let (run_svc, rev_svc) = admit_run(&f, desk_assoc, &format!("desk-svc-{idx}")).await;
        let svc_res = service
            .cancel(CancelWorkflowRequest {
                company_id: company,
                run_id: run_svc,
                actor,
                command_key: IdempotencyKey::parse(format!("svc-cancel-{idx}")).unwrap(),
                expected_revision: rev_svc,
            })
            .await;
        assert_eq!(
            svc_res.is_ok(),
            expected,
            "desk WorkflowService::cancel for {label}: {svc_res:?}"
        );
        assert_eq!(
            preflight,
            db_res.is_ok(),
            "application preflight and locked persistence must agree for {label}"
        );
    }

    // Company-scoped runs (no desk) belong to root managers (owner, root admin, root lead).
    let company_cases = [
        ("owner", owner.user_id(), true),
        ("root_admin", root_admin_no_view, true),
        ("root_lead", root_lead_with_view, true),
        ("parent_head", parent_head, false),
        ("team_head", team_head, false),
        ("sibling_head", sibling_head, false),
        ("member", member_with_view, false),
    ];
    for (idx, (label, user, expected)) in company_cases.into_iter().enumerate() {
        let actor = WorkflowActor::authenticated(user).unwrap();
        let preflight = authorizer
            .authorize(
                company,
                actor,
                RelatedAssociation::Company,
                WorkflowOperation::Cancel,
            )
            .await
            .is_ok();
        assert_eq!(preflight, expected, "company preflight for {label}");
        let (run, rev) = admit_run(&f, RelatedAssociation::Company, &format!("co-db-{idx}")).await;
        let db_res = p
            .cancel(CancelCommand {
                company_id: company,
                run_id: run,
                actor,
                command_key: IdempotencyKey::parse(format!("co-cancel-{idx}")).unwrap(),
                expected_revision: rev,
            })
            .await;
        assert_eq!(
            db_res.is_ok(),
            expected,
            "company locked controls::cancel for {label}: {db_res:?}"
        );
    }

    // Company-wide run listing (`inspectable_runs`) stays with company administration (owner/admin),
    // never a root lead or unit head (Plan 11 04A.3).
    assert!(
        p.inspectable_runs(company.as_uuid(), owner.user_id(), &[])
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        p.inspectable_runs(company.as_uuid(), root_admin_no_view, &[])
            .await
            .unwrap()
            .is_empty()
    );
    let (sample_run, _) = admit_run(&f, desk_assoc, "inspectable-sample").await;
    let expected_set: std::collections::HashSet<Uuid> =
        [sample_run.as_uuid()].into_iter().collect();
    let owner_runs = p
        .inspectable_runs(company.as_uuid(), owner.user_id(), &[sample_run.as_uuid()])
        .await
        .unwrap();
    assert_eq!(owner_runs, expected_set);
    let admin_runs = p
        .inspectable_runs(
            company.as_uuid(),
            root_admin_with_view,
            &[sample_run.as_uuid()],
        )
        .await
        .unwrap();
    assert_eq!(admin_runs, expected_set);
    let root_lead_runs = p
        .inspectable_runs(
            company.as_uuid(),
            root_lead_with_view,
            &[sample_run.as_uuid()],
        )
        .await
        .unwrap();
    assert!(
        root_lead_runs.is_empty(),
        "root lead must not inspect runs via company-wide inspectable_runs: {root_lead_runs:?}"
    );
}

#[tokio::test]
async fn run_control_company_admin_callers_exclude_root_lead_while_model_prices_admit_root_manager()
{
    let f = AdmissionFixture::new().await;
    let p = f.persistence();
    let company = f.binding.target.company;
    let owner = f.binding.target.actor;
    let root = DepartmentId::new(p.test_root_unit(company.as_uuid()).await);
    let team = create_unit(p, owner.user_id(), company.as_uuid(), "ops", None).await;

    let (root_admin, _) = company_person(p, company.as_uuid(), CompanyAccessRole::Admin).await;
    let (root_lead, root_lead_p) =
        company_person(p, company.as_uuid(), CompanyAccessRole::Member).await;
    assign_lead(p, owner.user_id(), company.as_uuid(), root, root_lead_p).await;
    let (team_lead, team_lead_p) =
        company_person(p, company.as_uuid(), CompanyAccessRole::Member).await;
    assign_lead(p, owner.user_id(), company.as_uuid(), team, team_lead_p).await;

    let admin_actor = WorkflowActor::authenticated(root_admin).unwrap();
    let root_lead_actor = WorkflowActor::authenticated(root_lead).unwrap();
    let team_lead_actor = WorkflowActor::authenticated(team_lead).unwrap();

    // 1. Company administration callers (owner + root admin ONLY; root lead & unit head refused):
    // Memory settings
    assert!(p.memory_tenant(company, owner).await.is_ok());
    assert!(p.memory_tenant(company, admin_actor).await.is_ok());
    assert!(matches!(
        p.memory_tenant(company, root_lead_actor).await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        p.memory_tenant(company, team_lead_actor).await,
        Err(AppError::NotFound(_))
    ));

    // Local agents pairing
    let pairing = |actor_id: Uuid| PairingCreate {
        id: PairingId::new(Uuid::new_v4()).unwrap(),
        company_id: company.as_uuid(),
        actor_id,
        code_hash: PairingCodeHash::from_secret(&format!("test-pairing-secret-{actor_id}")),
        replace_machine: None,
    };
    assert!(p.create_pairing(pairing(owner.user_id())).await.is_ok());
    assert!(p.create_pairing(pairing(root_admin)).await.is_ok());
    assert!(matches!(
        p.create_pairing(pairing(root_lead)).await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        p.create_pairing(pairing(team_lead)).await,
        Err(AppError::NotFound(_))
    ));

    // Workflow tools
    assert!(p.workflow_tools(company, owner).await.is_ok());
    assert!(p.workflow_tools(company, admin_actor).await.is_ok());
    assert!(matches!(
        p.workflow_tools(company, root_lead_actor).await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        p.workflow_tools(company, team_lead_actor).await,
        Err(AppError::NotFound(_))
    ));

    // TypeSafe (JEV) connections
    assert!(p.list_jev(company, owner).await.is_ok());
    assert!(p.list_jev(company, admin_actor).await.is_ok());
    assert!(matches!(
        p.list_jev(company, root_lead_actor).await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        p.list_jev(company, team_lead_actor).await,
        Err(AppError::NotFound(_))
    ));

    // ResourceDirectory::inspect: JEV is company administration, built-in messaging is any unit manager
    let jev_id = RuntimeResourceId::new(Uuid::new_v4());
    assert!(p.inspect(company, owner, jev_id).await.is_ok());
    assert!(p.inspect(company, admin_actor, jev_id).await.is_ok());
    assert!(matches!(
        p.inspect(company, root_lead_actor, jev_id).await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        p.inspect(company, team_lead_actor, jev_id).await,
        Err(AppError::NotFound(_))
    ));
    let messaging_id = RuntimeResourceId::new(company.as_uuid());
    assert!(
        p.inspect(company, root_lead_actor, messaging_id)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        p.inspect(company, team_lead_actor, messaging_id)
            .await
            .unwrap()
            .is_some()
    );

    // 2. Root manager caller (`save_model_price`): root lead IS admitted; sub-unit lead is refused.
    let price_write = |actor: Uuid, model: &str| PriceWrite {
        scope: UsageScope {
            company: company.as_uuid(),
            actor,
        },
        provider: ModelProvider::from("openai"),
        model: ModelName::from(model),
        expected_revision: None,
        rates: Some(PriceRates {
            input: TokenPrice::parse("1").unwrap(),
            output: TokenPrice::parse("2").unwrap(),
        }),
    };
    p.save_model_price(price_write(root_lead, "gpt-root-lead"))
        .await
        .expect("root manager may save model prices");
    assert!(matches!(
        p.save_model_price(price_write(team_lead, "gpt-team-lead"))
            .await,
        Err(AppError::NotFound(_))
    ));
}
