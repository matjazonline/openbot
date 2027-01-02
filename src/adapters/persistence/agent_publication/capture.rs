use super::*;
use crate::entities::skill::Skill;

#[derive(sqlx::FromRow)]
struct DraftRow {
    draft_revision: i64,
    slug: String,
    system_prompt: Option<String>,
    native_permissions: String,
    provider: Option<String>,
    model: Option<String>,
}
#[derive(sqlx::FromRow, PartialEq, Eq)]
struct SkillLink {
    skill_id: Uuid,
    assignment_id: Uuid,
    position: i32,
}

struct SkillSource {
    skill: Skill,
    required_tools: Vec<TypeName>,
}
impl TryFrom<super::super::skill::SkillDb> for SkillSource {
    type Error = AppError;
    fn try_from(row: super::super::skill::SkillDb) -> AppResult<Self> {
        let skill: Skill = row.try_into()?;
        let required_tools = skill
            .required_tools
            .iter()
            .map(|name| TypeName::parse(name.as_str()).map_err(|_| invalid()))
            .collect::<AppResult<Vec<_>>>()?;
        Ok(Self {
            skill,
            required_tools,
        })
    }
}

pub(super) async fn capture_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: AgentPublicationScope,
) -> AppResult<(AgentDraftRevision, ResolvedAgentDefinition)> {
    capture_with_ceiling_on(tx, scope, None).await
}

pub(super) async fn capture_with_ceiling_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: AgentPublicationScope,
    setup: Option<SetupPublication<'_>>,
) -> AppResult<(AgentDraftRevision, ResolvedAgentDefinition)> {
    let row: DraftRow = sqlx::query_as(
        "SELECT draft_revision,slug::text AS slug,system_prompt,provider,model,native_permissions \
         FROM agents WHERE company_id=$1 AND id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.agent.as_uuid())
    .fetch_one(&mut **tx)
    .await?;
    let revision =
        AgentDraftRevision::new(u64::try_from(row.draft_revision).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
    let model = explicit_model(row.provider, row.model)?;
    if let Some(model) = &model {
        let offered: bool = sqlx::query_scalar(
        "SELECT CASE WHEN cardinality(models) BETWEEN 1 AND $4 THEN $3=ANY(models) ELSE FALSE END          FROM company_model_connections WHERE company_id=$1 AND provider=$2 FOR SHARE"
    ).bind(scope.company.as_uuid()).bind(model.provider.as_str()).bind(&model.model)
        .bind(crate::use_cases::company::MAX_MODELS_PER_CONNECTION as i32)
        .fetch_optional(&mut **tx).await?.ok_or_else(unavailable)?;
        if !offered {
            return Err(unavailable());
        }
    }
    let bindings = super::super::agent_capability::bindings_on(
        tx,
        Some(scope.company.as_uuid()),
        scope.agent.as_uuid(),
    )
    .await?;
    let tools = super::tools::resolve_tools(tx, scope.company, &bindings, model.is_none()).await?;
    let skills =
        capture_skills(tx, scope, setup.as_ref().map_or(&[], |setup| setup.skills)).await?;
    let clearance = match setup {
        Some(setup) => setup.ceiling,
        None => {
            super::super::workflow::knowledge::actor_level_on(
                tx,
                scope.company,
                Some(scope.actor.user_id()),
            )
            .await?
        }
    };
    if skills
        .iter()
        .any(|entry| entry.skill.access_level > clearance)
    {
        return Err(AppError::Forbidden(
            "A pinned skill revision exceeds your access level.".into(),
        ));
    }
    // Read under the capture's row locks: what is published is in the agent's reach (01B.2).
    super::super::unit_resources::check_agent_reach_on(
        tx,
        scope.company,
        super::super::unit_resources::ReachFrom::Agent(scope.agent.as_uuid()),
        &tools,
        &skills,
        crate::app_error::UnitCheckStage::Publication,
    )
    .await?;
    super::super::unit_resources::check_agent_model_reach_on(
        tx,
        scope.company,
        super::super::unit_resources::ReachFrom::Agent(scope.agent.as_uuid()),
        model.as_ref(),
        crate::app_error::UnitCheckStage::Publication,
    )
    .await?;
    let draft = AgentDraft {
        company_id: scope.company,
        agent_id: scope.agent,
        revision,
        key: AgentKey::parse(row.slug).ok_or_else(invalid)?,
        instructions: row.system_prompt.unwrap_or_default(),
        native_permissions: crate::domain::local_agents::LocalPermissions::parse(
            &row.native_permissions,
        )
        .map_err(AppError::Internal)?,
        model,
        bindings,
        skills: skills
            .iter()
            .map(|assigned| AgentSkillAssignment {
                id: assigned.assignment_id,
                skill_id: assigned.skill.skill_id,
            })
            .collect(),
    };
    Ok((
        revision,
        resolve_agent(AgentResolutionFacts {
            draft,
            tools,
            skills,
            model_available: true,
        })?,
    ))
}

fn explicit_model(
    provider: Option<String>,
    model: Option<String>,
) -> AppResult<Option<ModelSettings>> {
    if provider.is_none() && model.is_none() {
        return Ok(None);
    }
    let (Some(provider), Some(model)) = (provider, model) else {
        return Err(unavailable());
    };
    if model.is_empty() || model.len() > 128 {
        return Err(unavailable());
    }
    Ok(Some(ModelSettings {
        provider: TypeName::parse(provider).map_err(|_| invalid())?,
        model,
        max_output_tokens: u32::try_from(
            crate::services::harness::runs::RigExecutionPolicy::default().request_output_tokens,
        )
        .map_err(|_| invalid())?,
    }))
}

async fn skill_links(
    db: &mut PgConnection,
    scope: AgentPublicationScope,
    lock: &str,
) -> AppResult<Vec<SkillLink>> {
    let rows = sqlx::query_as::<_, SkillLink>(&format!(
        "SELECT skill_id,assignment_id,position FROM agent_skills \
         WHERE company_id=$1 AND agent_id=$2 ORDER BY skill_id LIMIT 17{lock}"
    ))
    .bind(scope.company.as_uuid())
    .bind(scope.agent.as_uuid())
    .fetch_all(db)
    .await?;
    if rows.len() > crate::entities::agent::MAX_AGENT_SKILLS {
        return Err(invalid());
    }
    Ok(rows)
}

async fn capture_skills(
    tx: &mut Transaction<'_, Postgres>,
    scope: AgentPublicationScope,
    history: &[&super::super::skill::SetupSkillPin],
) -> AppResult<Vec<ResolvedAgentSkill>> {
    let mut links = skill_links(tx, scope, "").await?;
    let ids: Vec<_> = links.iter().map(|link| link.skill_id).collect();
    // Native deletion takes Skill -> draft link -> Assignment -> grant. Never reverse it.
    let rows = sqlx::query_as::<_, super::super::skill::SkillDb>(&format!(
        "SELECT {} FROM skills AS skill {} WHERE skill.company_id=$1 AND skill.id=ANY($2) \
         ORDER BY skill.id FOR SHARE OF skill",
        super::super::skill::SKILL_COLUMNS,
        super::super::skill::SKILL_JOIN,
    ))
    .bind(scope.company.as_uuid())
    .bind(&ids)
    .fetch_all(&mut **tx)
    .await?;
    if rows.len() != links.len() {
        return Err(unavailable());
    }
    let skills = rows
        .into_iter()
        .map(SkillSource::try_from)
        .collect::<AppResult<Vec<_>>>()?;
    if skill_links(tx, scope, " FOR SHARE").await? != links {
        return Err(conflict());
    }
    links.sort_by_key(|link| link.assignment_id);
    for link in &links {
        let live: Option<Uuid> = sqlx::query_scalar(
            "SELECT live_skill_id FROM agent_skill_assignments WHERE company_id=$1 \
             AND agent_id=$2 AND id=$3 AND skill_id=$4 FOR SHARE",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.agent.as_uuid())
        .bind(link.assignment_id)
        .bind(link.skill_id)
        .fetch_optional(&mut **tx)
        .await?
        .flatten();
        if live != Some(link.skill_id) {
            return Err(unavailable());
        }
    }
    let mut historical: std::collections::BTreeMap<_, _> =
        history.iter().map(|pin| (pin.skill(), *pin)).collect();
    if historical.len() != history.len() {
        return Err(invalid());
    }
    links.sort_by_key(|link| link.position);
    let mut result = Vec::with_capacity(links.len());
    for link in &links {
        let current = skills
            .iter()
            .find(|source| source.skill.id == link.skill_id)
            .ok_or_else(invalid)?;
        let definition = if let Some(pin) = historical.remove(&link.skill_id) {
            let identity = (&current.skill).into();
            let older = SkillSource::try_from(pin.load_on(tx, scope.company, &identity).await?)?;
            resolved_skill(scope.company, link.assignment_id, &older)?
        } else {
            resolved_skill(scope.company, link.assignment_id, current)?
        };
        result.push(definition);
    }
    if !historical.is_empty() {
        return Err(unavailable());
    }
    Ok(result)
}

fn resolved_skill(
    company: CompanyId,
    assignment: Uuid,
    source: &SkillSource,
) -> AppResult<ResolvedAgentSkill> {
    let skill = &source.skill;
    Ok(ResolvedAgentSkill {
        assignment_id: AgentSkillAssignmentId::new(assignment),
        skill: SkillSnapshot {
            company_id: company,
            unit_id: skill.unit_id.ok_or_else(invalid)?,
            skill_id: skill.id,
            revision_id: skill.current_revision_id,
            revision_number: skill.revision_number,
            access_level: skill.access_level,
            name: TypeName::parse(skill.slug.as_str()).map_err(|_| invalid())?,
            display_name: skill.name.clone(),
            instructions: skill.instructions.clone(),
            description: skill.description.clone(),
            files: skill.files.clone(),
            required_tools: source.required_tools.clone(),
        },
    })
}
