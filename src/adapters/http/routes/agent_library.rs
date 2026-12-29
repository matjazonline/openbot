//! Authenticated reads and operator-only management of global agent definitions.

use std::sync::Arc;

use axum::{
    Form, Json, Router,
    extract::{Path, State},
    http::StatusCode,
    response::Html,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    adapters::http::{app_state::AppState, pages},
    app_error::{AppError, AppResult},
    entities::{agent::Agent, user::Caller, value_objects::AvatarUrl},
    infra::config::AppConfig,
    use_cases::{
        agent::{AgentUseCases, AgentWrite},
        skill::{MAX_SKILL_PAGE_SIZE, SkillPageRequest, SkillUseCases},
        user::UserUseCases,
    },
};

use super::{agent::AgentJsonPayload, ui::workspace_user};

#[path = "agent_library_forms.rs"]
mod forms;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/ui/agent-library/create",
            axum::routing::post(forms::create),
        )
        .route(
            "/ui/agent-library/{agent_id}/save",
            axum::routing::post(forms::update),
        )
        .route("/api/agent-library", get(list_json).post(create_json))
        .route(
            "/api/agent-library/{id}",
            get(get_json).put(update_json).delete(delete_json),
        )
        .route("/api/agent-library/generate-prompt", post(generate_prompt))
        .route("/ui/agent-library", get(workspace))
        .route(
            "/ui/agent-library/generate-prompt",
            post(generate_prompt_fragment),
        )
}

#[derive(Serialize)]
struct LibraryAgentResponse {
    id: Uuid,
    scope: &'static str,
    name: String,
    slug: String,
    provider: Option<String>,
    model: Option<String>,
    system_prompt: Option<String>,
    description: Option<String>,
    avatar_url: Option<AvatarUrl>,
    created_by: crate::entities::creation::CreationProvenance,
    created_at: chrono::DateTime<chrono::Utc>,
    skill_ids: Vec<Uuid>,
}

impl LibraryAgentResponse {
    fn new(agent: Agent, skill_ids: Vec<Uuid>) -> Self {
        Self {
            id: agent.id,
            scope: "library",
            name: agent.name,
            slug: agent.slug,
            provider: agent.provider,
            model: agent.model,
            system_prompt: agent.system_prompt,
            description: agent.description,
            avatar_url: agent.avatar_url,
            created_by: agent.created_by,
            created_at: agent.created_at,
            skill_ids,
        }
    }
}

fn write(payload: AgentJsonPayload) -> Result<AgentWrite, AppError> {
    let avatar_url = payload.avatar_url().map_err(AppError::BadRequest)?;
    Ok(AgentWrite {
        tool_bindings: None,
        name: payload.name,
        slug: payload.slug,
        open_to_public: payload.open_to_public,
        selected_user_ids: payload.selected_user_ids.flatten(),
        confirm_spam_disabled: payload.confirm_spam_disabled,
        provider: payload.provider,
        model: payload.model,
        system_prompt: payload.system_prompt,
        native_permissions: payload.native_permissions,
        description: payload.description,
        skill_ids: payload.skill_ids.unwrap_or_default(),
        avatar_url,
        created_by: None,
    })
}

async fn list_json(
    State(agents): State<Arc<AgentUseCases>>,
    State(skills): State<Arc<SkillUseCases>>,
    caller: Caller,
) -> AppResult<Json<Vec<LibraryAgentResponse>>> {
    let mut response = Vec::new();
    for agent in agents.library_agents_for(&caller).await? {
        let capabilities = skills
            .library_agent_capabilities(agent.id)
            .await?
            .ok_or_else(|| AppError::NotFound("Library agent not found.".into()))?;
        response.push(LibraryAgentResponse::new(
            agent,
            capabilities.skills.iter().map(|skill| skill.id).collect(),
        ));
    }
    Ok(Json(response))
}

async fn get_json(
    State(agents): State<Arc<AgentUseCases>>,
    State(skills): State<Arc<SkillUseCases>>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> AppResult<Json<LibraryAgentResponse>> {
    let agent = agents
        .library_agent_for(&caller, id)
        .await?
        .ok_or_else(|| AppError::NotFound("Library agent not found.".into()))?;
    let capabilities = skills
        .library_agent_capabilities(id)
        .await?
        .ok_or_else(|| AppError::NotFound("Library agent not found.".into()))?;
    Ok(Json(LibraryAgentResponse::new(
        agent,
        capabilities.skills.iter().map(|skill| skill.id).collect(),
    )))
}

async fn create_json(
    State(agents): State<Arc<AgentUseCases>>,
    State(skills): State<Arc<SkillUseCases>>,
    caller: Caller,
    Json(payload): Json<AgentJsonPayload>,
) -> AppResult<(StatusCode, Json<LibraryAgentResponse>)> {
    agents.authorize_library(&caller)?;
    let agent = agents
        .create_library_agent(&caller, write(payload)?)
        .await?;
    let capabilities = skills
        .library_agent_capabilities(agent.id)
        .await?
        .ok_or_else(|| AppError::NotFound("Library agent not found.".into()))?;
    Ok((
        StatusCode::CREATED,
        Json(LibraryAgentResponse::new(
            agent,
            capabilities.skills.iter().map(|skill| skill.id).collect(),
        )),
    ))
}

async fn update_json(
    State(agents): State<Arc<AgentUseCases>>,
    State(skills): State<Arc<SkillUseCases>>,
    caller: Caller,
    Path(id): Path<Uuid>,
    Json(mut payload): Json<AgentJsonPayload>,
) -> AppResult<Json<LibraryAgentResponse>> {
    agents
        .library_agent_for(&caller, id)
        .await?
        .ok_or_else(|| AppError::NotFound("Library agent not found".into()))?;
    let stored = skills
        .library_agent_capabilities(id)
        .await?
        .ok_or_else(|| AppError::NotFound("Library agent not found".into()))?;
    payload.preserve_capabilities(&stored);
    let agent = agents
        .update_library_agent(&caller, id, write(payload)?)
        .await?;
    let capabilities = skills
        .library_agent_capabilities(id)
        .await?
        .ok_or_else(|| AppError::NotFound("Library agent not found.".into()))?;
    Ok(Json(LibraryAgentResponse::new(
        agent,
        capabilities.skills.iter().map(|skill| skill.id).collect(),
    )))
}

async fn delete_json(
    State(agents): State<Arc<AgentUseCases>>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> AppResult<StatusCode> {
    agents.delete_library_agent(&caller, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PromptPayload {
    instructions: String,
    provider: Option<String>,
    model: Option<String>,
}

#[derive(Serialize)]
struct PromptResponse {
    system_prompt: String,
}

#[derive(Deserialize)]
struct PromptForm {
    instructions: String,
    provider: Option<String>,
    model: Option<String>,
    id_prefix: Option<String>,
}

async fn generate_prompt_fragment(
    State(agents): State<Arc<AgentUseCases>>,
    caller: Caller,
    Form(form): Form<PromptForm>,
) -> AppResult<Html<String>> {
    let prompt = agents
        .generate_library_system_prompt(
            &caller,
            &form.instructions,
            form.provider.as_deref(),
            form.model.as_deref(),
            None,
        )
        .await?;
    Ok(Html(pages::agent_prompt_generated(
        form.id_prefix.as_deref().unwrap_or("new"),
        &prompt,
    )))
}

async fn generate_prompt(
    State(agents): State<Arc<AgentUseCases>>,
    caller: Caller,
    Json(payload): Json<PromptPayload>,
) -> AppResult<Json<PromptResponse>> {
    let system_prompt = agents
        .generate_library_system_prompt(
            &caller,
            &payload.instructions,
            payload.provider.as_deref(),
            payload.model.as_deref(),
            None,
        )
        .await?;
    Ok(Json(PromptResponse { system_prompt }))
}

async fn workspace(
    State(agents): State<Arc<AgentUseCases>>,
    State(skills): State<Arc<SkillUseCases>>,
    State(users): State<Arc<UserUseCases>>,
    State(config): State<Arc<AppConfig>>,
    caller: Caller,
) -> AppResult<Html<String>> {
    // The operator-checked read comes first: nothing about the library is read for anyone else.
    let library_agents = agents.library_agents_for(&caller).await?;
    let account = users
        .get_user_by_id(caller.user_id)
        .await?
        .ok_or(AppError::InvalidCredentials)?;
    let account_email = account.email.as_str().into();
    let workspace_user = workspace_user(&account, &account_email, &config);
    let skill_page = skills
        .list_library_page(SkillPageRequest {
            before: None,
            limit: MAX_SKILL_PAGE_SIZE,
        })
        .await?;
    let mut rows = String::new();
    for agent in library_agents {
        let capabilities = skills
            .library_agent_capabilities(agent.id)
            .await?
            .ok_or_else(|| AppError::NotFound("Library agent not found.".into()))?;
        let draft = pages::AgentDraft {
            name: &agent.name,
            slug: &agent.slug,
            system_prompt: agent.system_prompt.as_deref().unwrap_or(""),
            native_permissions: agent.native_permissions,
            description: agent.description.as_deref().unwrap_or(""),
            provider: agent.provider.as_deref().unwrap_or(""),
            model: agent.model.as_deref().unwrap_or(""),
            skill_ids: capabilities.skills.iter().map(|skill| skill.id).collect(),
            avatar_url: agent
                .avatar_url
                .as_ref()
                .map(AvatarUrl::as_str)
                .unwrap_or(""),
            advanced: true,
            ..pages::AgentDraft::default()
        };
        rows.push_str(&format!(
                r#"<form method="post" action="/ui/agent-library/{id}/save" class="card bg-base-200 p-4 space-y-4" data-submit="save-library-agent" data-agent-id="{id}">{fields}<div class="flex gap-2"><button class="btn btn-primary btn-sm">Save</button><button type="button" class="btn btn-error btn-outline btn-sm" data-action="delete-library-agent" data-agent-id="{id}">Delete</button></div></form>"#,
                id = agent.id,
                fields = pages::library_agent_fields_with_capabilities(
                    &draft,
                    Some(agent.id),
                    pages::AgentCapabilityOptions { skills: &skill_page.items },
                ),
            ));
    }
    let create_fields = pages::library_agent_fields_with_capabilities(
        &pages::AgentDraft {
            advanced: true,
            ..pages::AgentDraft::default()
        },
        None,
        pages::AgentCapabilityOptions {
            skills: &skill_page.items,
        },
    );
    let content = format!(
        r#"<main class="flex-1 overflow-auto p-8"><div class="mx-auto max-w-4xl"><h1 class="text-2xl font-bold">Agent library</h1><p class="mb-6 opacity-70">Live global definitions available to every company.</p>
    <form method="post" action="/ui/agent-library/create" class="card mb-6 bg-base-200 p-4 space-y-2" data-submit="create-library-agent">
      <h2 class="font-bold">New library agent</h2>
      {create_fields}
      <div><button class="btn btn-primary btn-sm">Create</button></div>
    </form>
    <div class="space-y-3">{}</div></div></main>"#,
        if rows.is_empty() {
            "<p class=\"opacity-60\">No library agents yet.</p>".into()
        } else {
            rows
        },
        create_fields = create_fields,
    );
    Ok(Html(pages::ui_shell(&pages::UiShell {
        title: "Agent library",
        user: &workspace_user,
        company: None,
        section: pages::UiSection::Dashboard,
        content: &content,
    })))
}

#[cfg(test)]
#[path = "agent_library_authorization_tests.rs"]
mod authorization_tests;
