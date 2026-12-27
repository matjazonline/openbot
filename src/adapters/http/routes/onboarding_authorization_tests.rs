use super::super::authorization_test_support::{Fixture, ScopeCase, denied};
use super::*;

#[tokio::test]
async fn onboarding_page_hides_foreign_companies_and_refuses_members() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    for ScopeCase {
        companies,
        user,
        company_id: id,
        status,
        ..
    } in f.denial_cases()
    {
        denied(
            channel_step(
                State(companies),
                State(f.agents.clone()),
                State(f.users.clone()),
                State(f.config.clone()),
                Fixture::auth(user),
                Path(id),
            )
            .await,
            status,
            &f.foreign.name,
        )
        .await;
    }
}

#[tokio::test]
async fn onboarding_submission_key_is_required_and_denials_propagate() {
    use crate::adapters::persistence::{
        onboarding::PostgresOnboarding, workflow::provisioning::ProvisioningDeployment,
    };
    let Some(f) = Fixture::new().await else {
        return;
    };
    let onboarding = Arc::new(OnboardingUseCases::new(
        f.persistence.clone(),
        f.persistence.clone(),
        Arc::new(PostgresOnboarding::new(
            f.persistence.as_ref().clone(),
            ProvisioningDeployment::new(
                crate::adapters::persistence::test_support::shipped_catalogue(),
                &[],
                "agents.test",
            ),
        )),
        f.agents.clone(),
    ));
    for key in [None, Some("malformed".into())] {
        let form = OnboardingChannelForm {
            name: String::new(),
            instructions: String::new(),
            library_agent_ids: None,
            submission_key: key,
            department_name: None,
        };
        assert!(matches!(form.submission(), Err(AppError::BadRequest(_))));
    }
    for ScopeCase {
        companies,
        user,
        company_id,
        status,
        ..
    } in f.denial_cases()
    {
        denied(
            create_agents(
                State(onboarding.clone()),
                State(companies),
                State(f.agents.clone()),
                State(f.users.clone()),
                State(f.config.clone()),
                Fixture::auth(user),
                Path(company_id),
                Form(OnboardingChannelForm {
                    name: "Custom".into(),
                    instructions: "Help customers".into(),
                    library_agent_ids: None,
                    submission_key: Some(Uuid::new_v4().to_string()),
                    department_name: None,
                }),
            )
            .await,
            status,
            &f.foreign.name,
        )
        .await;
    }
}

#[tokio::test]
async fn delegated_admin_routes_onboarding_hides_from_leads_and_admins() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let d = f.delegation().await;
    for user in [&d.lead, &d.admin] {
        denied(
            channel_step(
                State(f.companies.clone()),
                State(f.agents.clone()),
                State(f.users.clone()),
                State(f.config.clone()),
                Fixture::auth(user),
                Path(f.company.id),
            )
            .await,
            axum::http::StatusCode::NOT_FOUND,
            &f.company.name,
        )
        .await;
    }
}

#[tokio::test]
async fn sandbox_visibility_production_onboarding_refuses_a_current_sandbox_owner() {
    use crate::{
        application::ports::sandbox::{CreateSandbox, SandboxPersistence},
        domain::workflow::CompanyId,
        entities::{access_level::AccessLevel, company::SandboxKind},
    };
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (sandbox, _) = f
        .persistence
        .create_sandbox(&CreateSandbox {
            source: CompanyId::new(f.company.id),
            creator: f.owner.id,
            kind: SandboxKind::Interactive,
            label: "Onboarding sandbox".into(),
            ttl: chrono::Duration::minutes(10),
            ceiling: AccessLevel::PUBLIC,
        })
        .await
        .unwrap();
    sqlx::query("UPDATE sandbox_companies SET status='ready' WHERE company_id=$1")
        .bind(sandbox.id)
        .execute(f.persistence.pool())
        .await
        .unwrap();
    assert!(
        f.companies
            .owned_company(f.owner.id, sandbox.id)
            .await
            .is_ok()
    );
    denied(
        channel_step(
            State(f.companies.clone()),
            State(f.agents.clone()),
            State(f.users.clone()),
            State(f.config.clone()),
            Fixture::auth(&f.owner),
            Path(sandbox.id),
        )
        .await,
        axum::http::StatusCode::NOT_FOUND,
        &sandbox.name,
    )
    .await;
}
