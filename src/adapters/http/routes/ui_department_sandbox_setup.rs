//! The root Blueprint page's clone action and its source-scoped result.
use super::*;
use crate::{
    application::{
        ports::sandbox_setup::{CloneCompanySetup, SandboxSetupResult, SetupClass},
        workflow::{IdempotencyKey, WorkflowActor},
    },
    domain::workflow::CompanyId,
};

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/ui/companies/{company_id}/departments/{department_id}/blueprint/clone",
            post(clone_setup).layer(DefaultBodyLimit::max(8 * 1024)),
        )
        .route(
            "/ui/companies/{company_id}/blueprint/sandboxes/{sandbox_id}",
            get(manifest),
        )
}

pub(super) async fn append_action(
    workspace: &Workspace,
    company: Uuid,
    root: DepartmentId,
    html: &mut String,
) -> AppResult<()> {
    let Some(setup) = workspace.blueprints.sandbox_setup() else {
        return Ok(());
    };
    if !setup
        .can_clone(
            CompanyId::new(company),
            root,
            WorkflowActor::authenticated(workspace.user_id)?,
        )
        .await?
    {
        return Ok(());
    }
    let key = Uuid::new_v4();
    html.push_str(&format!(r##"
        <form hx-post="/ui/companies/{company}/departments/{root}/blueprint/clone" hx-target="#blueprint-sandbox-result"
              hx-disabled-elt="find button" hx-indicator="#blueprint-sandbox-progress">
            <input type="hidden" id="blueprint-sandbox-key" name="key" value="{key}">
            <label>Sandbox name <input class="input" name="label" maxlength="255" required></label>
            <label>Keep for (days) <input class="input" type="number" name="ttl_days" min="1" max="7" value="1" required></label>
            <label>Knowledge document IDs <input class="input" name="knowledge" autocomplete="off" placeholder="Optional, comma-separated"></label>
            <button type="submit" class="btn">Clone company setup</button>
            <span id="blueprint-sandbox-progress" class="htmx-indicator" role="status">Cloning setup…</span>
        </form>
        <div id="blueprint-sandbox-result" aria-live="polite"></div>
    "##));
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CloneForm {
    key: String,
    label: String,
    ttl_days: u8,
    #[serde(default)]
    knowledge: String,
}

#[instrument(skip_all)]
async fn clone_setup(
    workspace: Workspace,
    Path((source, root)): Path<(Uuid, Uuid)>,
    request: axum::extract::Request,
) -> AppResult<Html<String>> {
    let setup = workspace.blueprints.sandbox_setup().ok_or_else(missing)?;
    let source = CompanyId::new(source);
    let root = DepartmentId::new(root);
    let actor = WorkflowActor::authenticated(workspace.user_id)?;
    if !setup.can_clone(source, root, actor).await? {
        return Err(missing());
    }
    let Form(form) = Form::<CloneForm>::from_request(request, &())
        .await
        .map_err(|_| AppError::BadRequest("Invalid clone setup form".into()))?;
    let knowledge = form
        .knowledge
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(Uuid::parse_str)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| AppError::BadRequest("Knowledge document IDs must be UUIDs".into()))?;
    if !(1..=7).contains(&form.ttl_days) {
        return Err(AppError::BadRequest(
            "Sandbox lifetime must be one to seven days".into(),
        ));
    }
    let command = CloneCompanySetup {
        source,
        root,
        actor,
        key: IdempotencyKey::parse(form.key)?,
        label: form.label,
        ttl: chrono::Duration::days(i64::from(form.ttl_days)),
        knowledge,
    };
    match setup.clone_setup(command).await {
        Ok(result) => {
            let mut html = render(source, result);
            use std::fmt::Write as _;
            let _ = write!(
                html,
                r#"<input type="hidden" id="blueprint-sandbox-key" name="key" value="{}" hx-swap-oob="true">"#,
                Uuid::new_v4()
            );
            Ok(Html(html))
        }
        Err(error) => Ok(Html(panel_error(&shown(error)?))),
    }
}

#[instrument(skip_all)]
async fn manifest(
    workspace: Workspace,
    Path((source, sandbox)): Path<(Uuid, Uuid)>,
) -> AppResult<Html<String>> {
    let setup = workspace.blueprints.sandbox_setup().ok_or_else(missing)?;
    let source = CompanyId::new(source);
    let result = setup
        .manifest(
            source,
            CompanyId::new(sandbox),
            WorkflowActor::authenticated(workspace.user_id)?,
        )
        .await?;
    Ok(Html(render(source, result)))
}

fn missing() -> AppError {
    AppError::NotFound("Sandbox source or setup was not found".into())
}

fn render(source: CompanyId, result: SandboxSetupResult) -> String {
    use std::fmt::Write as _;
    let mut html = format!(
        "<section><h3>Company setup cloned</h3><p>Sandbox {}</p><p><a href=\"/ui/companies/{}/blueprint/sandboxes/{}\">Clone manifest</a></p><dl>",
        result.company.as_uuid(),
        source.as_uuid(),
        result.company.as_uuid()
    );
    for object in &result.manifest.objects {
        let class = match object.class {
            SetupClass::Promotable => "Promotable",
            SetupClass::CloneOnly => "Read-only setup",
        };
        let _ = write!(
            html,
            "<dt>{} {}</dt><dd>{class}</dd>",
            pages::escape_html_text(&object.kind),
            pages::escape_html_text(&object.logical_name)
        );
    }
    html.push_str("</dl><h4>Stand-ins</h4><ul>");
    for person in &result.manifest.standins {
        let _ = write!(
            html,
            "<li>{} ({})</li>",
            pages::escape_html_text(&person.label),
            pages::escape_html_text(&person.local_address)
        );
    }
    html.push_str("</ul><h4>Omissions</h4><ul>");
    for item in &result.manifest.omissions {
        let _ = write!(
            html,
            "<li>{} · {} ({})</li>",
            pages::escape_html_text(&item.object),
            pages::escape_html_text(&item.reason),
            item.count
        );
    }
    html.push_str("</ul></section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::http::routes::authorization_test_support::Fixture;
    use crate::adapters::persistence::{
        blueprint_apply::{PostgresBlueprintApply, sandbox_setup::PostgresSandboxSetup},
        test_support::provisioning_templates,
    };
    use crate::entities::department::ArchivedUnits;
    use axum::{body::Body, http::Request};

    #[tokio::test]
    async fn blueprint_ui_root_clone_form_installs_and_reloads_an_owner_scoped_manifest() {
        let Some(fixture) = Fixture::new().await else {
            return;
        };
        let persistence = (*fixture.persistence).clone();
        let templates = provisioning_templates();
        let apply = PostgresBlueprintApply::new(persistence, templates.clone());
        let spam = crate::use_cases::agent::SpamScanning::Available;
        let blueprints = std::sync::Arc::new(
            crate::application::blueprint::BlueprintUseCases::new(
                fixture.persistence.clone(),
                fixture.persistence.clone(),
                std::sync::Arc::new(apply.clone()),
                spam,
                templates.blueprint(),
            )
            .with_sandbox_setup(std::sync::Arc::new(PostgresSandboxSetup::new(apply, spam))),
        );
        let as_user = |user| {
            let mut workspace = super::super::super::tests::workspace(&fixture, user);
            workspace.blueprints = blueprints.clone();
            workspace
        };
        let source = fixture.company.id;
        let root = fixture
            .departments()
            .visible_departments(fixture.owner.id, source, ArchivedUnits::Exclude)
            .await
            .unwrap()
            .into_iter()
            .find(|department| department.is_root)
            .unwrap();
        let child = super::super::super::tests::create(&fixture, "Child", "sandbox-child").await;
        let path = || Path((source, root.id.as_uuid()));
        let form = super::super::export_panel(as_user(&fixture.owner), path())
            .await
            .unwrap()
            .0;
        assert!(form.contains(&format!(
            "/ui/companies/{source}/departments/{}/blueprint/clone",
            root.id
        )));
        assert!(form.contains("Clone company setup") && form.contains("Cloning setup"));
        let non_root =
            super::super::export_panel(as_user(&fixture.owner), Path((source, child.as_uuid())))
                .await
                .unwrap()
                .0;
        assert!(!non_root.contains("Clone company setup"));
        let key = form
            .split_once("name=\"key\" value=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let request = |ttl_days| {
            Request::builder()
                .method("POST")
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(Body::from(format!(
                    "key={key}&label=Browser+fixture&ttl_days={ttl_days}"
                )))
                .unwrap()
        };
        assert!(matches!(
            clone_setup(as_user(&fixture.member), path(), request(2)).await,
            Err(AppError::NotFound(_))
        ));
        assert!(matches!(
            clone_setup(as_user(&fixture.owner), path(), request(0)).await,
            Err(AppError::BadRequest(_))
        ));
        let result = clone_setup(as_user(&fixture.owner), path(), request(2))
            .await
            .unwrap()
            .0;
        let lifecycle: (Uuid, bool) = sqlx::query_as(
            "SELECT company_id,expires_at-created_at BETWEEN interval '47 hours' AND interval '49 hours'
             FROM sandbox_companies WHERE source_company_id=$1 AND status='ready'",
        ).bind(source).fetch_one(fixture.persistence.pool()).await.unwrap();
        assert!(lifecycle.1);
        assert!(result.contains(&format!(
            "/ui/companies/{source}/blueprint/sandboxes/{}",
            lifecycle.0
        )));
        assert!(result.contains("hx-swap-oob"));
        assert!(!result.contains(key));
        let reload = manifest(as_user(&fixture.owner), Path((source, lifecycle.0)))
            .await
            .unwrap()
            .0;
        assert!(reload.contains("Company setup cloned"));
        assert!(matches!(
            manifest(as_user(&fixture.member), Path((source, lifecycle.0))).await,
            Err(AppError::NotFound(_))
        ));
    }
}
