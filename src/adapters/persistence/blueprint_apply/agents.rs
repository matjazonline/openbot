//! Agent steps: the product's create, then the draft save and its publication (03C.2).
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{Bound, Context, unbound};
use crate::adapters::persistence::company_agent::{
    AgentCreationPlacement, CompanyAgentCreation, create_company_agent_on,
};
use crate::app_error::{AppError, AppResult};
use crate::application::agent::{
    AgentPublicationKey, AgentPublicationScope, AgentToolAssignment, AgentToolChoice,
    SaveCompanyAgent,
};
use crate::application::blueprint::operation::{AgentChanges, NewAgent, ResolvedTool};
use crate::domain::workflow::CompanyId;
use crate::entities::agent_capability::{AgentDraftRevision, AgentId};
use crate::entities::creation::CreationProvenance;
use crate::use_cases::agent::{AgentPlacement, AgentWrite};

/// Create the agent through the product's create (r2.3), then give it the document's tools and
/// skills through the draft save and its publication.
pub(super) async fn create(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &mut Bound,
    agent: &NewAgent,
) -> AppResult<()> {
    let unit = bound.unit(&agent.unit)?;
    let mut write = new_write(agent, context);
    validate_on(tx, context, &mut write).await?;
    let id = Uuid::new_v4();
    let creation = CompanyAgentCreation {
        id,
        write,
        placement: AgentCreationPlacement::Complete(AgentPlacement {
            department: unit,
            role: None,
        }),
    };
    // Boxed: creation provisions the agent's principal and desk.
    let created = Box::pin(create_company_agent_on(
        tx,
        context.templates,
        context.company(),
        context.actor(),
        creation,
    ))
    .await?;
    let agent_id = AgentId::new(id);
    bound
        .agents
        .insert(agent.slug.to_string(), (agent_id, created.principal));
    if agent.tools.is_empty() && agent.skills.is_empty() {
        return Ok(());
    }
    let mut write = stored_write(tx, context.company(), agent_id).await?;
    write.skill_ids = agent
        .skills
        .iter()
        .map(|skill| bound.skill(skill))
        .collect::<AppResult<_>>()?;
    let tools = assignments(tx, context.company(), id, &agent.tools).await?;
    Box::pin(save_and_publish_on(
        tx,
        context,
        agent_id,
        write,
        Some(tools),
    ))
    .await
}

/// The stored agent with its changed fields, saved and published.
pub(super) async fn update(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    agent: AgentId,
    changes: &AgentChanges,
) -> AppResult<()> {
    let live = context
        .inputs
        .agents
        .iter()
        .find(|candidate| candidate.record.id == agent)
        .ok_or_else(unbound)?;
    let mut write = stored_write(tx, context.company(), agent).await?;
    let current: Vec<Uuid> = live.skills.iter().map(|skill| skill.id).collect();
    apply_changes(&mut write, changes, current, bound)?;
    let tools = match &changes.tools {
        Some(change) => {
            Some(assignments(tx, context.company(), agent.as_uuid(), &change.to).await?)
        }
        None => None,
    };
    Box::pin(save_and_publish_on(tx, context, agent, write, tools)).await
}

fn new_write(agent: &NewAgent, context: &Context<'_>) -> AgentWrite {
    AgentWrite {
        name: agent.name.clone(),
        slug: agent.slug.to_string(),
        open_to_public: agent.open_to_public.unwrap_or_default(),
        selected_user_ids: None,
        confirm_spam_disabled: false,
        provider: Some(agent.model.provider.to_string()),
        model: Some(agent.model.model.to_string()),
        system_prompt: agent.prompt.clone(),
        native_permissions: agent.native_permissions.unwrap_or_default(),
        description: agent.description.clone(),
        tool_bindings: None,
        skill_ids: Vec::new(),
        avatar_url: None,
        created_by: Some(CreationProvenance::user(context.actor().user_id())),
    }
}

/// The owner's validations of an agent write (03B.4): its normalization, the public-ingress
/// interlock (r2.7) and the company's model connections.
async fn validate_on(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    write: &mut AgentWrite,
) -> AppResult<()> {
    write.normalize()?;
    context
        .command
        .spam
        .check_public_ingress(write.open_to_public, write.confirm_spam_disabled)?;
    let connections = crate::adapters::persistence::company::model_connections_on(
        tx,
        context.company().as_uuid(),
    )
    .await?;
    crate::use_cases::agent::model_preparation::validate_model_selection(&connections, write)
}

/// Save the draft and publish it, one revision in this transaction (03C.2).
async fn save_and_publish_on(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    agent: AgentId,
    mut write: AgentWrite,
    tools: Option<Vec<AgentToolAssignment>>,
) -> AppResult<()> {
    validate_on(tx, context, &mut write).await?;
    let scope = AgentPublicationScope {
        company: context.company(),
        actor: context.actor(),
        agent,
    };
    let revision: i64 =
        sqlx::query_scalar("SELECT draft_revision FROM agents WHERE company_id = $1 AND id = $2")
            .bind(context.company().as_uuid())
            .bind(agent.as_uuid())
            .fetch_one(&mut **tx)
            .await?;
    let expected_revision = u64::try_from(revision)
        .ok()
        .and_then(|revision| AgentDraftRevision::new(revision).ok())
        .ok_or_else(|| AppError::Internal("Invalid agents.draft_revision".into()))?;
    let mut request = SaveCompanyAgent {
        scope,
        expected_revision,
        write,
        tools,
    };
    crate::adapters::persistence::agent_authoring::save_company_agent_on(tx, &mut request).await?;
    let key = AgentPublicationKey::parse(format!(
        "blueprint:{}:{}",
        context.application,
        agent.as_uuid()
    ))
    .map_err(AppError::Internal)?;
    crate::adapters::persistence::agent_publication::publish_current_on(tx, scope, key).await?;
    Ok(())
}

/// The stored agent as a whole write: the owner replaces every field it is given.
async fn stored_write(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    agent: AgentId,
) -> AppResult<AgentWrite> {
    use crate::adapters::persistence::agent::{AGENT_COLUMNS, AgentDb};
    let stored: crate::entities::agent::Agent = sqlx::query_as::<_, AgentDb>(&format!(
        "SELECT {AGENT_COLUMNS} FROM agents AS agent WHERE agent.company_id = $1 AND agent.id = $2"
    ))
    .bind(company.as_uuid())
    .bind(agent.as_uuid())
    .fetch_one(&mut **tx)
    .await?
    .try_into()?;
    let skill_ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT skill_id FROM agent_skills WHERE agent_id = $1 ORDER BY position",
    )
    .bind(agent.as_uuid())
    .fetch_all(&mut **tx)
    .await?;
    Ok(AgentWrite {
        name: stored.name,
        slug: stored.slug.to_string(),
        open_to_public: stored.open_to_public,
        selected_user_ids: stored.selected_user_ids.clone(),
        confirm_spam_disabled: false,
        provider: stored.provider,
        model: stored.model,
        system_prompt: stored.system_prompt,
        native_permissions: stored.native_permissions,
        description: stored.description,
        tool_bindings: None,
        skill_ids,
        avatar_url: stored.avatar_url,
        created_by: None,
    })
}

fn apply_changes(
    write: &mut AgentWrite,
    changes: &AgentChanges,
    current_skills: Vec<Uuid>,
    bound: &Bound,
) -> AppResult<()> {
    if let Some(change) = &changes.name {
        write.name = change.to.clone();
    }
    if let Some(change) = &changes.description {
        write.description = change.to.clone();
    }
    if let Some(change) = &changes.prompt {
        write.system_prompt = change.to.clone();
    }
    if let Some(change) = &changes.model {
        write.provider = change.to.as_ref().map(|model| model.provider.to_string());
        write.model = change.to.as_ref().map(|model| model.model.to_string());
    }
    if let Some(change) = &changes.open_to_public {
        write.open_to_public = change.to;
    }
    if let Some(change) = &changes.native_permissions {
        write.native_permissions = change.to;
    }
    write.skill_ids = match &changes.skills {
        Some(change) => change
            .to
            .iter()
            .map(|skill| bound.skill(skill))
            .collect::<AppResult<_>>()?,
        None => current_skills,
    };
    Ok(())
}

/// The document's tools as the owner's choices. A choice equal to a live binding's names that
/// binding, so the save keeps its row (S3); a kept tool takes its live binding's choice.
async fn assignments(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    agent: Uuid,
    tools: &[ResolvedTool],
) -> AppResult<Vec<AgentToolAssignment>> {
    let previous = crate::adapters::persistence::agent_capability::bindings_on(
        tx,
        Some(company.as_uuid()),
        agent,
    )
    .await?;
    let mut assignments = Vec::with_capacity(tools.len());
    for tool in tools {
        let choice = match tool {
            ResolvedTool::Builtin { tool, .. } => AgentToolChoice::Builtin { tool: *tool },
            ResolvedTool::Mcp {
                connection,
                operation,
                reviewed_version,
                remote_name,
                ..
            } => AgentToolChoice::Mcp {
                connection: *connection,
                operation: operation.clone(),
                reviewed_version: *reviewed_version,
                remote_name: crate::domain::entities::mcp::McpToolName::try_from(
                    remote_name.clone(),
                )
                .map_err(AppError::BadRequest)?,
            },
            ResolvedTool::Http {
                connection,
                operation,
                ..
            } => AgentToolChoice::Http {
                connection: *connection,
                operation: operation.clone(),
            },
            ResolvedTool::Kept { binding, .. } => {
                let live = previous
                    .iter()
                    .find(|candidate| candidate.id.as_uuid() == *binding)
                    .ok_or_else(|| {
                        AppError::Conflict("a kept tool's binding changed; plan again".into())
                    })?;
                AgentToolChoice::from_source(&live.source)?
            }
        };
        let alias = tool.alias().clone();
        let binding = previous
            .iter()
            .find(|candidate| {
                candidate.alias == alias
                    && AgentToolChoice::from_source(&candidate.source)
                        .ok()
                        .as_ref()
                        == Some(&choice)
            })
            .map(|candidate| candidate.id);
        assignments.push(AgentToolAssignment {
            binding,
            alias,
            choice,
        });
    }
    Ok(assignments)
}
