use super::super::authorization_test_support::{Fixture, ScopeCase, denied};
use super::*;

#[tokio::test]
async fn company_pages_and_writes_distinguish_foreign_member_and_database_failure() {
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
            edit_company_form(State(companies.clone()), Fixture::auth(user), Path(id)).await,
            status,
            &f.foreign.name,
        )
        .await;
        denied(
            cancel_company_edit(State(companies.clone()), Fixture::auth(user), Path(id)).await,
            status,
            &f.foreign.name,
        )
        .await;
        let form = || {
            serde_json::from_value(serde_json::json!({"name":"Changed","slug":"changed"})).unwrap()
        };
        denied(
            update_company(
                State(companies.clone()),
                Fixture::auth(user),
                Path(id),
                Form(form()),
            )
            .await,
            status,
            &f.foreign.name,
        )
        .await;
        denied(
            update_company_json(
                State(companies.clone()),
                Fixture::auth(user),
                Path(id),
                Json(form()),
            )
            .await,
            status,
            &f.foreign.name,
        )
        .await;
        denied(
            delete_company(State(companies.clone()), Fixture::auth(user), Path(id)).await,
            status,
            &f.foreign.name,
        )
        .await;
        denied(
            delete_company_json(State(companies), Fixture::auth(user), Path(id)).await,
            status,
            &f.foreign.name,
        )
        .await;
    }
}

/// Owner-only company settings: a unit lead and a root admin are told nothing (Plan06 02A.4).
#[tokio::test]
async fn delegated_admin_routes_company_settings_hide_from_leads_and_admins() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let d = f.delegation().await;
    for user in [&d.lead, &d.admin] {
        denied(
            edit_company_form(
                State(f.companies.clone()),
                Fixture::auth(user),
                Path(f.company.id),
            )
            .await,
            axum::http::StatusCode::NOT_FOUND,
            &f.company.name,
        )
        .await;
        denied(
            delete_company(
                State(f.companies.clone()),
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
async fn company_agent_procedures_toggle_http_routes_enforce_owner_only_and_preserve_classic_rename()
 {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let d = f.delegation().await;
    assert!(!f.company.allow_agent_procedures);

    // Non-owner admin, unit lead, and member cannot flip allow_agent_procedures via HTTP routes.
    for user in [&d.admin, &d.lead, &f.member] {
        let enable_form = || CompanyForm {
            name: f.company.name.clone(),
            slug: f.company.slug.to_string(),
            avatar_url: None,
            default_add_3rd_party: Some(true),
            allow_agent_procedures: Some(true),
        };
        denied(
            update_company_json(
                State(f.companies.clone()),
                Fixture::auth(user),
                Path(f.company.id),
                Json(enable_form()),
            )
            .await,
            axum::http::StatusCode::NOT_FOUND,
            &f.company.name,
        )
        .await;
        denied(
            update_company(
                State(f.companies.clone()),
                Fixture::auth(user),
                Path(f.company.id),
                Form(enable_form()),
            )
            .await,
            axum::http::StatusCode::NOT_FOUND,
            &f.company.name,
        )
        .await;
    }
    assert!(
        !f.companies
            .owned_company(f.owner.id, f.company.id)
            .await
            .unwrap()
            .allow_agent_procedures
    );

    // Owner enables toggle via JSON route.
    update_company_json(
        State(f.companies.clone()),
        Fixture::auth(&f.owner),
        Path(f.company.id),
        Json(CompanyForm {
            name: f.company.name.clone(),
            slug: f.company.slug.to_string(),
            avatar_url: None,
            default_add_3rd_party: Some(true),
            allow_agent_procedures: Some(true),
        }),
    )
    .await
    .expect("owner enables toggle");
    assert!(
        f.companies
            .owned_company(f.owner.id, f.company.id)
            .await
            .unwrap()
            .allow_agent_procedures
    );

    // Classic edit form carries hidden field and classic rename omitting the field preserves true.
    let edit_html = edit_company_form(
        State(f.companies.clone()),
        Fixture::auth(&f.owner),
        Path(f.company.id),
    )
    .await
    .unwrap()
    .0;
    assert!(
        edit_html.contains(r#"<input type="hidden" name="allow_agent_procedures" value="true">"#)
    );
    let _ = update_company(
        State(f.companies.clone()),
        Fixture::auth(&f.owner),
        Path(f.company.id),
        Form(CompanyForm {
            name: "Renamed Corp".into(),
            slug: f.company.slug.to_string(),
            avatar_url: None,
            default_add_3rd_party: Some(true),
            allow_agent_procedures: None,
        }),
    )
    .await
    .expect("classic rename succeeds");
    assert!(
        f.companies
            .owned_company(f.owner.id, f.company.id)
            .await
            .unwrap()
            .allow_agent_procedures
    );

    // Owner disables toggle again.
    update_company_json(
        State(f.companies.clone()),
        Fixture::auth(&f.owner),
        Path(f.company.id),
        Json(CompanyForm {
            name: "Renamed Corp".into(),
            slug: f.company.slug.to_string(),
            avatar_url: None,
            default_add_3rd_party: Some(true),
            allow_agent_procedures: Some(false),
        }),
    )
    .await
    .expect("owner disables toggle");
    assert!(
        !f.companies
            .owned_company(f.owner.id, f.company.id)
            .await
            .unwrap()
            .allow_agent_procedures
    );
}
