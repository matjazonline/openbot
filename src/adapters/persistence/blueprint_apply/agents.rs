//! Agent steps: the product's create, then the draft save and its publication (03C.2).
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{Bound, Context, unbound};
use crate::adapters::persistence::company_agent::{
    AgentCreationPlacement, CompanyAgentCreation, create_company_agent_on,
};
use crate::app_error::{AppError, AppResult};
use crate::application::agent::{
    AgentParameterDigest, AgentPublicationKey, AgentPublicationScope, AgentToolAssignment,
    AgentToolChoice, SaveCompanyAgent,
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
    if let Some(setup) = context.setup {
        return Box::pin(create_setup_on(
            tx, context, setup, bound, agent, unit, write,
        ))
        .await;
    }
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

async fn create_setup_on(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    setup: &super::sandbox_setup::ApplySetup<'_>,
    bound: &mut Bound,
    agent: &NewAgent,
    unit: crate::entities::department::DepartmentId,
    mut draft: AgentWrite,
) -> AppResult<()> {
    draft.normalize()?;
    context
        .command
        .spam
        .check_public_ingress(draft.open_to_public, draft.confirm_spam_disabled)?;
    let (principal, identity) = crate::adapters::persistence::company_agent::create_setup_agent_on(
        tx,
        setup.authority,
        context.company(),
        context.actor(),
        unit,
        &draft,
    )
    .await?;
    let scope = identity.scope();
    let active = setup.agents.get(agent.slug.as_str()).ok_or_else(unbound)?;
    draft.skill_ids = agent
        .skills
        .iter()
        .map(|skill| bound.skill(skill))
        .collect::<AppResult<_>>()?;
    let mut revision = AgentDraftRevision::new(1).map_err(AppError::Internal)?;
    let mut matching_publication = None;
    if let Some(active) = active {
        let mut published = draft.clone();
        let model = active.model.as_ref().ok_or_else(|| {
            AppError::BadRequest("Sandbox hosted publication requires a model".into())
        })?;
        published.provider = Some(model.provider.to_string());
        published.model = Some(model.model.clone());
        published.system_prompt = Some(active.instructions.clone());
        published.native_permissions = active.native_permissions;
        published.skill_ids = active
            .skills
            .iter()
            .map(|skill| bound.skills.get(&skill.slug).copied().ok_or_else(unbound))
            .collect::<AppResult<_>>()?;
        let same_fields = published.provider == draft.provider
            && published.model == draft.model
            && published.system_prompt == draft.system_prompt
            && published.native_permissions == draft.native_permissions
            && published.skill_ids == draft.skill_ids;
        let history = selected_skill_history(bound, scope, &active.skills, &published.skill_ids)?;
        let (published_tools, workflow_policy_revisions) =
            setup_tool_assignments(tx, setup, scope, &active.tools).await?;
        save_setup_draft(tx, &identity, revision, published, published_tools).await?;
        let key = AgentPublicationKey::parse(format!("sandbox-setup:{}", scope.agent.as_uuid()))
            .map_err(AppError::Internal)?;
        let result = crate::adapters::persistence::agent_publication::publish_setup_agent_on(
            tx, &identity, key, &history,
        )
        .await?;
        for tool in &result.definition.tools {
            if let Some(revision) = workflow_policy_revisions.get(&tool.binding.alias)
                && tool.policy.policy_revision != *revision
            {
                return Err(AppError::BadRequest(
                    "The immutable agent publication did not capture its local registration revision".into(),
                ));
            }
        }
        if same_fields {
            matching_publication = Some(
                result
                    .definition
                    .tools
                    .iter()
                    .map(|tool| (tool.binding.alias.clone(), Some(tool.binding.id)))
                    .collect::<Vec<_>>(),
            );
        }
        let mapped_skills =
            projected_installed_skills(bound, &result.definition.skills, &active.skills)?;
        let mapped = super::sandbox_setup::capture::projected_agent(
            tx,
            result.definition,
            mapped_skills,
            true,
        )
        .await?;
        if &mapped != active {
            return Err(AppError::BadRequest(
                "The immutable agent revision does not match the setup projection".into(),
            ));
        }
        revision = AgentDraftRevision::new(2).map_err(AppError::Internal)?;
    }
    let mut draft_tools =
        assignments(tx, scope.company, scope.agent.as_uuid(), &agent.tools).await?;
    if let Some(workflows) = setup.workflow_graph.draft_tools.get(agent.slug.as_str()) {
        let previous = crate::adapters::persistence::agent_capability::bindings_on(
            tx,
            Some(scope.company.as_uuid()),
            scope.agent.as_uuid(),
        )
        .await?;
        for tool in workflows {
            if tool.position > draft_tools.len() {
                return Err(unbound());
            }
            let (choice, _) = setup_workflow_choice(tx, setup, scope, &tool.selection).await?;
            let binding = previous
                .iter()
                .find(|binding| {
                    binding.alias == tool.alias
                        && AgentToolChoice::from_source(&binding.source).as_ref().ok()
                            == Some(&choice)
                })
                .map(|binding| binding.id);
            draft_tools.insert(
                tool.position,
                AgentToolAssignment {
                    alias: tool.alias.clone(),
                    binding,
                    choice,
                },
            );
        }
    }
    let draft_bindings = draft_tools
        .iter()
        .map(|tool| (tool.alias.clone(), tool.binding));
    if matching_publication
        .as_ref()
        .is_none_or(|published| !draft_bindings.eq(published.iter().cloned()))
    {
        save_setup_draft(tx, &identity, revision, draft, draft_tools).await?;
    }
    bound
        .agents
        .insert(agent.slug.to_string(), (scope.agent, principal));
    Ok(())
}

fn selected_skill_history<'a>(
    bound: &'a Bound,
    scope: AgentPublicationScope,
    selections: &[super::sandbox_setup::document::ActiveSkill],
    skill_ids: &[Uuid],
) -> AppResult<super::SetupSkillSelections<'a>> {
    let mut pins = Vec::new();
    for (selection, skill_id) in selections.iter().zip(skill_ids) {
        if let Some(position) = selection.historical {
            let pin = bound
                .setup_skill_history
                .get(skill_id)
                .and_then(|history| history.get(position))
                .ok_or_else(unbound)?;
            pins.push(pin);
        }
    }
    Ok(super::SetupSkillSelections { scope, pins })
}

fn projected_installed_skills(
    bound: &Bound,
    resolved: &[crate::application::agent::ResolvedAgentSkill],
    expected: &[super::sandbox_setup::document::ActiveSkill],
) -> AppResult<Vec<super::sandbox_setup::document::ActiveSkill>> {
    if resolved.len() != expected.len() {
        return Err(unbound());
    }
    resolved
        .iter()
        .zip(expected)
        .map(|(resolved, selection)| {
            let skill_id = bound
                .skills
                .get(&selection.slug)
                .copied()
                .ok_or_else(unbound)?;
            if resolved.skill.skill_id != skill_id {
                return Err(unbound());
            }
            if let Some(position) = selection.historical {
                let older = bound
                    .setup_skill_history
                    .get(&skill_id)
                    .and_then(|history| history.get(position))
                    .ok_or_else(unbound)?;
                if resolved.skill.revision_id != older.revision() {
                    return Err(unbound());
                }
            }
            super::sandbox_setup::capture::projected_skill(
                &resolved.skill,
                selection.slug.clone(),
                selection.historical,
            )
        })
        .collect()
}

async fn save_setup_draft(
    tx: &mut Transaction<'_, Postgres>,
    identity: &crate::adapters::persistence::company_agent::SetupAgent<'_>,
    revision: AgentDraftRevision,
    write: AgentWrite,
    tools: Vec<AgentToolAssignment>,
) -> AppResult<()> {
    let mut command = SaveCompanyAgent {
        scope: identity.scope(),
        expected_revision: revision,
        write,
        tools: Some(tools),
    };
    crate::adapters::persistence::agent_authoring::save_setup_agent_on(tx, identity, &mut command)
        .await?;
    Ok(())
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

async fn setup_tool_assignments(
    tx: &mut Transaction<'_, Postgres>,
    setup: &super::sandbox_setup::ApplySetup<'_>,
    scope: AgentPublicationScope,
    tools: &[super::sandbox_setup::document::ActiveTool],
) -> AppResult<(
    Vec<AgentToolAssignment>,
    std::collections::BTreeMap<crate::entities::agent_capability::AgentToolAlias, u64>,
)> {
    use super::sandbox_setup::document::ActiveToolSource;
    let company = scope.company;
    let mut assignments = Vec::with_capacity(tools.len());
    let mut workflow_policy_revisions = std::collections::BTreeMap::new();
    for tool in tools {
        let choice = match &tool.source {
            ActiveToolSource::Builtin { tool } => AgentToolChoice::Builtin { tool: *tool },
            ActiveToolSource::Http {
                original,
                operation,
            } => AgentToolChoice::Http {
                connection: setup_connection_id(tx, company, "http", *original).await?,
                operation: operation.clone(),
            },
            ActiveToolSource::Mcp {
                original,
                operation,
                remote_name,
            } => {
                let connection = setup_connection_id(tx, company, "mcp", *original).await?;
                let reviewed_version = sqlx::query_scalar(
                    "SELECT version FROM workflow_mcp_operations
                     WHERE company_id=$1 AND connection_id=$2 AND name=$3 AND revoked_at IS NULL",
                )
                .bind(company.as_uuid())
                .bind(connection)
                .bind(operation.as_str())
                .fetch_one(&mut **tx)
                .await?;
                AgentToolChoice::Mcp {
                    connection,
                    operation: operation.clone(),
                    reviewed_version,
                    remote_name: remote_name.clone(),
                }
            }
            ActiveToolSource::Workflow { selection, .. } => {
                let (choice, revision) = setup_workflow_choice(tx, setup, scope, selection).await?;
                workflow_policy_revisions.insert(tool.alias.clone(), revision);
                choice
            }
        };
        assignments.push(AgentToolAssignment {
            binding: None,
            alias: tool.alias.clone(),
            choice,
        });
    }
    Ok((assignments, workflow_policy_revisions))
}

async fn setup_workflow_choice(
    tx: &mut Transaction<'_, Postgres>,
    setup: &super::sandbox_setup::ApplySetup<'_>,
    scope: AgentPublicationScope,
    selection: &super::sandbox_setup::workflow_graph::WorkflowSelection,
) -> AppResult<(AgentToolChoice, u64)> {
    let resolved = super::sandbox_setup::workflow_graph::replay_selection_on(
        tx,
        setup,
        scope.company,
        scope.actor,
        selection,
    )
    .await?;
    let choice = AgentToolChoice::Workflow {
        registration: resolved.name,
        workflow: resolved.workflow,
        version: resolved.version,
        params_digest: AgentParameterDigest::of(&resolved.params)?,
    };
    Ok((
        choice,
        u64::try_from(resolved.revision).map_err(|_| unbound())?,
    ))
}

async fn setup_connection_id(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    kind: &str,
    original: Uuid,
) -> AppResult<Uuid> {
    sqlx::query_scalar(
        "SELECT connection_id FROM sandbox_connection_stubs WHERE company_id=$1 AND kind=$2 AND source_connection_id=$3",
    ).bind(company.as_uuid()).bind(kind).bind(original).fetch_optional(&mut **tx).await?
        .ok_or_else(|| AppError::BadRequest("An active agent tool has no matching setup connection".into()))
}
