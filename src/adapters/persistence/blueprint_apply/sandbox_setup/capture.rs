//! Capture the ordinary root export and a bounded, credential-free extension in one view.
use std::collections::{BTreeMap, HashMap};

use sqlx::{PgConnection, Postgres, Transaction, types::Json};
use uuid::Uuid;

use crate::{
    adapters::persistence::{
        blueprint, company, skill::SetupSkillRevision,
        workflow::provisioning::ProvisioningDeployment,
    },
    app_error::{AppError, AppResult},
    application::{
        agent::{ResolvedAgentDefinition, ResolvedAgentSkill, SkillSnapshot},
        blueprint::{canonical, export},
        ports::blueprint::{SkillRecord, UnitState},
        workflow::WorkflowActor,
    },
    domain::workflow::{CompanyId, TypeName},
    entities::{
        access_level::AccessLevel, department::DepartmentId, skill_bundle::SkillFile,
        transport::PrincipalId, value_objects::DepartmentSlug,
    },
};

use super::document::{self, Capture, Person, SetupDocument};

pub(super) fn missing() -> AppError {
    AppError::NotFound("Sandbox source or setup was not found".into())
}

/// The same owner/admin and effective-level facts used by p01 admission and operator resolution.
pub(super) async fn source_level(
    db: &mut PgConnection,
    source: CompanyId,
    actor: WorkflowActor,
) -> AppResult<AccessLevel> {
    let level: i16 = sqlx::query_scalar(
        "SELECT content_access_level::smallint FROM membership_of($1,$2)
         WHERE role IN ('owner','admin') AND public.company_is_production($2)",
    )
    .bind(actor.user_id())
    .bind(source.as_uuid())
    .fetch_optional(db)
    .await?
    .ok_or_else(missing)?;
    AccessLevel::try_from(level).map_err(|_| document::invalid("invalid source clearance"))
}

pub(super) async fn lock_source(
    db: &mut PgConnection,
    source: CompanyId,
    actor: WorkflowActor,
) -> AppResult<AccessLevel> {
    sqlx::query_scalar::<_, Uuid>("SELECT id FROM users WHERE id=$1 FOR SHARE")
        .bind(actor.user_id())
        .fetch_optional(&mut *db)
        .await?
        .ok_or_else(missing)?;
    company::sandbox::lock_source(db, source.as_uuid()).await?;
    source_level(db, source, actor).await
}

pub(super) async fn begin_read(tx: &mut Transaction<'_, Postgres>) -> AppResult<()> {
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut **tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout = '5000ms'")
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[derive(sqlx::FromRow)]
struct CapturedPerson {
    original: Uuid,
    label: String,
    address: String,
    level: i16,
    root_owner: bool,
    root_admin: bool,
}

async fn capture_people(
    db: &mut PgConnection,
    company: CompanyId,
    root: DepartmentId,
    named: &[Uuid],
) -> AppResult<Vec<Person>> {
    let rows = sqlx::query_as::<_, CapturedPerson>(
        "SELECT principal.id AS original, principal.display_label AS label, address.slug::text AS address,
                member.access_level::smallint AS level, company.user_id=principal.user_id AS root_owner,
                EXISTS (SELECT 1 FROM department_roles AS role WHERE role.company_id=principal.company_id
                     AND role.department_id=member.department_id AND role.principal_id=principal.id
                     AND role.role='admin') AS root_admin
         FROM department_members AS member
         JOIN companies AS company ON company.id=member.company_id
         JOIN principals AS principal ON (principal.company_id,principal.id)=(member.company_id,member.principal_id)
         JOIN addresses AS address ON (address.company_id,address.principal_id)=(principal.company_id,principal.id)
           AND address.target_kind='principal' AND address.is_primary
         WHERE member.company_id=$1 AND member.department_id=$2 AND principal.kind='person'
           AND principal.id=ANY($3) ORDER BY principal.id LIMIT $4",
    )
    .bind(company.as_uuid())
    .bind(root.as_uuid())
    .bind(named)
    .bind(document::MAX_PEOPLE + 1)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|person| Person {
            original: PrincipalId::new(person.original),
            label: person.label,
            address: person.address,
            root_level: person.level,
            root_owner: person.root_owner,
            root_admin: person.root_admin,
        })
        .collect())
}

pub(super) async fn production(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    company: CompanyId,
    root: DepartmentId,
    actor: WorkflowActor,
    selected_knowledge: &[Uuid],
    lock: bool,
) -> AppResult<Capture> {
    let allowed = source_level(tx, company, actor).await?;
    if company::root_on(tx, company).await? != root {
        return Err(missing());
    }
    let state = blueprint::read(
        tx,
        company.as_uuid(),
        root,
        templates.catalogue(),
        blueprint::PrincipalProjection::ConfiguredAddresses,
    )
    .await?;
    let blueprint = export::export(&state)?;
    let base_blueprint_digest = canonical::document_digest(&blueprint)?;
    let mut named: Vec<Uuid> = state
        .principals
        .iter()
        .filter(|principal| !principal.agent && principal.slug.is_some())
        .map(|principal| principal.id.as_uuid())
        .collect();
    let units: HashMap<Uuid, DepartmentSlug> = state
        .units
        .iter()
        .map(|unit| (unit.department.id.as_uuid(), unit.department.slug.clone()))
        .collect();
    let learning = super::learning::capture(tx, company, &units).await?;
    named.extend(
        learning
            .iter()
            .filter_map(|pass| pass.seat)
            .map(PrincipalId::as_uuid),
    );
    let bindings = super::binding_setup::capture(tx, company, &state, actor, true, lock).await?;
    let responders = super::responders::capture(tx, company, actor, &state, false, lock).await?;
    named.extend(
        responders
            .iter()
            .flat_map(|responder| {
                responder
                    .seat
                    .into_iter()
                    .chain(responder.reviewers.iter().copied())
            })
            .map(PrincipalId::as_uuid),
    );
    named.extend(
        bindings
            .iter()
            .filter_map(|binding| binding.responder_reviewer)
            .map(PrincipalId::as_uuid),
    );
    named.extend(
        bindings
            .iter()
            .filter_map(|binding| binding.selected.as_ref())
            .filter_map(|selection| selection.policy.as_ref())
            .flat_map(|policy| policy.reviewers().iter().copied()),
    );
    let people = capture_people(tx, company, root, &named).await?;
    let stubs = super::stubs::capture(tx, company, &units, true, lock).await?;
    let active = capture_active_agents(tx, company, &state, false, lock).await?;
    let workflow_graph = super::workflow_graph::capture(
        tx,
        company,
        &state,
        &units,
        &active.selected,
        super::workflow_graph::CaptureMode::Production { lock },
        responders
            .iter()
            .filter(|responder| responder.seat.is_some())
            .map(|responder| responder.pin),
    )
    .await?;
    let (assets, content_level) = super::assets::capture(
        tx,
        company,
        actor,
        &state,
        selected_knowledge,
        active.skill_history,
    )
    .await?;
    let ceiling = stubs
        .iter()
        .map(|stub| stub.connection.level())
        .fold(content_level, i16::max);
    if ceiling > allowed.as_i16() {
        return Err(AppError::Forbidden(
            "The selected sandbox setup exceeds your access level".into(),
        ));
    }
    Capture::new(
        SetupDocument {
            format: document::VERSION,
            source: company,
            ceiling,
            base_blueprint_digest,
            blueprint,
            people,
            stubs,
            agents: active.selected,
            learning,
            bindings,
            responders,
            workflow_graph,
            inherited_losses: Vec::new(),
            assets: BTreeMap::new(),
        },
        assets,
    )
}

struct ActiveAgents {
    selected: BTreeMap<String, Option<document::ActiveAgent>>,
    skill_history: BTreeMap<String, Vec<SetupSkillRevision>>,
}

async fn capture_active_agents(
    db: &mut PgConnection,
    company: CompanyId,
    state: &UnitState,
    local: bool,
    lock: bool,
) -> AppResult<ActiveAgents> {
    let ids: Vec<_> = state
        .agents
        .iter()
        .map(|agent| agent.id.as_uuid())
        .collect();
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT active.agent_id,revision.content FROM agent_active_revisions AS active
         JOIN agent_revisions AS revision ON (revision.company_id,revision.agent_id,revision.id)=(active.company_id,active.agent_id,active.revision_id)
         WHERE active.company_id=$1 AND active.agent_id=ANY($2)",
    ).bind(company.as_uuid()).bind(&ids).fetch_all(&mut *db).await?;
    let mut revisions: HashMap<_, _> = rows.into_iter().collect();
    let mut skill_agents = Vec::new();
    let mut definitions = Vec::with_capacity(state.agents.len());
    for agent in &state.agents {
        let active = if let Some(bytes) = revisions.remove(&agent.id.as_uuid()) {
            let decoded = ResolvedAgentDefinition::decode(bytes.as_bytes())?;
            if decoded.company_id != company || decoded.agent_id != agent.id {
                return Err(document::invalid("immutable agent revision scope changed"));
            }
            if lock {
                crate::adapters::persistence::workflow::agent_authority::check_native_definition_on(db, &decoded).await?;
            } else {
                check_projected_grants(db, &decoded).await?;
            }
            if !decoded.skills.is_empty() {
                crate::adapters::persistence::unit_resources::check_agent_reach_on(
                    db,
                    company,
                    crate::adapters::persistence::unit_resources::ReachFrom::Agent(
                        agent.id.as_uuid(),
                    ),
                    &[],
                    &decoded.skills,
                    crate::app_error::UnitCheckStage::Publication,
                )
                .await?;
                skill_agents.push(agent.id.as_uuid());
            }
            Some(decoded)
        } else {
            None
        };
        definitions.push((agent.slug.as_str(), active));
    }
    let (mut pins, skill_history) =
        capture_skill_history(db, company, &state.skills, &skill_agents).await?;
    let mut selected = BTreeMap::new();
    for (slug, active) in definitions {
        let active = if let Some(decoded) = active {
            let skills = decoded
                .skills
                .iter()
                .enumerate()
                .map(|(position, assigned)| {
                    let position = i16::try_from(position).map_err(|_| unknown_skill())?;
                    let key = (decoded.agent_id.as_uuid(), position);
                    pins.remove(&key).ok_or_else(unknown_skill)?.check(assigned)
                })
                .collect::<AppResult<_>>()?;
            Some(Box::pin(projected_agent(db, decoded, skills, local)).await?)
        } else {
            None
        };
        selected.insert(slug.to_owned(), active);
    }
    if !pins.is_empty() {
        return Err(unknown_skill());
    }
    Ok(ActiveAgents {
        selected,
        skill_history,
    })
}

fn unknown_skill() -> AppError {
    document::invalid("a published skill revision is unavailable in the exported tree")
}

#[derive(sqlx::FromRow)]
struct SkillPinRow {
    agent_id: Uuid,
    position: i16,
    assignment_id: Uuid,
    skill_id: Uuid,
    unit_id: Uuid,
    owner_slug: String,
    current_revision_id: Uuid,
    revision_id: Uuid,
    revision_number: i32,
    revision_slug: String,
    name: String,
    description: String,
    instructions: String,
    files: Json<Vec<SkillFile>>,
    required_tools: Vec<String>,
}

struct CapturedSkillPin {
    owner_slug: String,
    assignment_id: Uuid,
    skill_id: Uuid,
    revision_id: Uuid,
    revision_number: i32,
    historical: Option<usize>,
    content_digest: String,
}

impl CapturedSkillPin {
    fn check(self, selected: &ResolvedAgentSkill) -> AppResult<document::ActiveSkill> {
        if self.assignment_id != selected.assignment_id.as_uuid()
            || self.skill_id != selected.skill.skill_id
            || self.revision_id != selected.skill.revision_id
            || self.revision_number != selected.skill.revision_number
        {
            return Err(unknown_skill());
        }
        let projection = projected_skill(&selected.skill, self.owner_slug, self.historical)?;
        if projection.content_digest != self.content_digest {
            return Err(unknown_skill());
        }
        Ok(projection)
    }
}

type SkillPins = BTreeMap<(Uuid, i16), CapturedSkillPin>;
type SkillHistory = BTreeMap<String, Vec<SetupSkillRevision>>;

async fn capture_skill_history(
    db: &mut PgConnection,
    company: CompanyId,
    visible: &[SkillRecord],
    agents: &[Uuid],
) -> AppResult<(SkillPins, SkillHistory)> {
    if agents.is_empty() {
        return Ok((BTreeMap::new(), BTreeMap::new()));
    }
    let visible: HashMap<_, _> = visible
        .iter()
        .map(|skill| (skill.current_revision_id, skill))
        .collect();
    let heads: Vec<_> = visible.keys().copied().collect();
    let rows = read_skill_pins(db, company, &heads, agents).await?;
    let mut pins = BTreeMap::new();
    let mut history: SkillHistory = BTreeMap::new();
    let mut historical_positions = HashMap::new();
    for row in rows {
        let owner = visible
            .get(&row.current_revision_id)
            .ok_or_else(unknown_skill)?;
        if owner.unit.as_uuid() != row.unit_id || owner.slug.as_str() != row.owner_slug {
            return Err(unknown_skill());
        }
        let content = SetupSkillRevision {
            slug: TypeName::parse(&row.revision_slug).map_err(|_| unknown_skill())?,
            name: row.name,
            description: row.description,
            instructions: row.instructions,
            files: row.files.0,
            required_tools: row
                .required_tools
                .iter()
                .map(|name| TypeName::parse(name).map_err(|_| unknown_skill()))
                .collect::<AppResult<_>>()?,
        };
        let content_digest = canonical::digest_of(&content)?;
        let historical = if row.revision_id == row.current_revision_id {
            None
        } else {
            let index = historical_positions
                .entry(row.revision_id)
                .or_insert_with(|| {
                    let revisions = history.entry(row.owner_slug.clone()).or_default();
                    let index = revisions.len();
                    revisions.push(content);
                    index
                });
            Some(*index)
        };
        let key = (row.agent_id, row.position);
        if pins
            .insert(
                key,
                CapturedSkillPin {
                    owner_slug: row.owner_slug,
                    assignment_id: row.assignment_id,
                    skill_id: row.skill_id,
                    revision_id: row.revision_id,
                    revision_number: row.revision_number,
                    historical,
                    content_digest,
                },
            )
            .is_some()
        {
            return Err(unknown_skill());
        }
    }
    Ok((pins, history))
}

async fn read_skill_pins(
    db: &mut PgConnection,
    company: CompanyId,
    heads: &[Uuid],
    agents: &[Uuid],
) -> AppResult<Vec<SkillPinRow>> {
    Ok(sqlx::query_as(
        "SELECT member.agent_id,member.position,member.assignment_id,member.skill_id,
                skill.unit_id,skill.slug::text AS owner_slug,skill.current_revision_id,
                revision.id AS revision_id,revision.number AS revision_number,
                revision.slug::text AS revision_slug,revision.name,revision.description,
                revision.instructions,revision.files,revision.required_tools
           FROM agent_active_revisions AS active
           JOIN agent_revision_skills AS member ON
                (member.company_id,member.agent_id,member.revision_id)=
                (active.company_id,active.agent_id,active.revision_id)
           JOIN skills AS skill ON (skill.company_id,skill.id)=(member.company_id,member.skill_id)
           JOIN skill_revisions AS revision ON (revision.company_id,revision.skill_id,revision.id)=
                (member.company_id,member.skill_id,member.skill_revision_id)
           WHERE active.company_id=$1 AND active.agent_id=ANY($2)
             AND skill.current_revision_id=ANY($3) AND revision.access_level=0
           ORDER BY skill.id,revision.number,member.agent_id,member.position",
    )
    .bind(company.as_uuid())
    .bind(agents)
    .bind(heads)
    .fetch_all(db)
    .await?)
}

pub(in crate::adapters::persistence::blueprint_apply) fn projected_skill(
    skill: &SkillSnapshot,
    slug: String,
    historical: Option<usize>,
) -> AppResult<document::ActiveSkill> {
    if skill.access_level != AccessLevel::PUBLIC {
        return Err(AppError::Forbidden(
            "Blueprints require public skill revisions.".into(),
        ));
    }
    let content_digest = canonical::digest_of(&SetupSkillRevision::from_snapshot(skill))?;
    Ok(document::ActiveSkill {
        slug,
        historical,
        content_digest,
    })
}

async fn check_projected_grants(
    db: &mut PgConnection,
    decoded: &crate::application::agent::ResolvedAgentDefinition,
) -> AppResult<()> {
    let tools: Vec<_> = decoded
        .tools
        .iter()
        .map(|tool| tool.binding.id.as_uuid())
        .collect();
    let skills: Vec<_> = decoded
        .skills
        .iter()
        .map(|skill| skill.assignment_id.as_uuid())
        .collect();
    if tools.is_empty() && skills.is_empty() {
        return Ok(());
    }
    let complete: bool = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM agent_binding_grants WHERE company_id=$1 AND agent_id=$2
                      AND binding_id=ANY($3) AND revoked_at IS NULL)=cardinality($3)
             AND (SELECT count(*) FROM agent_skill_grants AS active_grant
                  JOIN agent_skill_assignments AS skill ON (skill.company_id,skill.agent_id,skill.id,skill.live_skill_id)=
                      (active_grant.company_id,active_grant.agent_id,active_grant.assignment_id,active_grant.skill_id)
                  WHERE active_grant.company_id=$1 AND active_grant.agent_id=$2 AND active_grant.assignment_id=ANY($4)
                      AND active_grant.revoked_at IS NULL)=cardinality($4)",
    ).bind(decoded.company_id.as_uuid()).bind(decoded.agent_id.as_uuid()).bind(&tools).bind(&skills).fetch_one(db).await?;
    if !complete {
        return Err(document::invalid(
            "a published agent grant is no longer available",
        ));
    }
    Ok(())
}

pub(in crate::adapters::persistence::blueprint_apply) async fn projected_agent(
    db: &mut PgConnection,
    decoded: crate::application::agent::ResolvedAgentDefinition,
    skills: Vec<document::ActiveSkill>,
    local: bool,
) -> AppResult<document::ActiveAgent> {
    use crate::entities::agent_capability::AgentBindingSource;

    let company = decoded.company_id.as_uuid();
    let mut tools = Vec::new();
    for tool in &decoded.tools {
        let source = match &tool.binding.source {
            AgentBindingSource::Builtin { tool } => {
                document::ActiveToolSource::Builtin { tool: *tool }
            }
            AgentBindingSource::Http {
                connection,
                operation,
            } => document::ActiveToolSource::Http {
                original: original_connection(db, company, "http", *connection, local).await?,
                operation: operation.clone(),
            },
            AgentBindingSource::Mcp {
                connection,
                operation,
                remote_name,
                ..
            } => document::ActiveToolSource::Mcp {
                original: original_connection(db, company, "mcp", *connection, local).await?,
                operation: operation.clone(),
                remote_name: remote_name.clone(),
            },
            AgentBindingSource::Workflow {
                registration,
                workflow,
                version,
                params,
            } => {
                if tool.policy.policy_revision == 0 {
                    return Err(document::invalid(
                        "a workflow tool lacks trusted publication evidence",
                    ));
                }
                let physical = super::workflow_graph::Pin {
                    workflow: *workflow,
                    version: *version,
                };
                let logical =
                    super::workflow_graph::normalized_pin(db, decoded.company_id, physical, local)
                        .await?;
                let selection = super::workflow_graph::captured_selection(
                    db,
                    decoded.company_id,
                    registration.clone(),
                    physical,
                    logical,
                    params.clone(),
                    local,
                )
                .await?;
                document::ActiveToolSource::Workflow {
                    selection,
                    policy: document::WorkflowToolPolicy {
                        capability: tool.policy.capability.clone(),
                        effect: tool.policy.effect,
                        recovery: tool.policy.recovery,
                        approval_required: tool.approval_required,
                    },
                }
            }
        };
        let contract_digest = match &source {
            document::ActiveToolSource::Workflow { policy, .. } => {
                canonical::digest_of(&(&tool.input_schema, &tool.output_schema, policy))?
            }
            _ => canonical::digest_of(&(
                &tool.input_schema,
                &tool.output_schema,
                &tool.policy,
                tool.approval_required,
            ))?,
        };
        tools.push(document::ActiveTool {
            alias: tool.binding.alias.clone(),
            source,
            contract_digest,
        });
    }
    Ok(document::ActiveAgent {
        model: decoded.model,
        instructions: decoded.instructions,
        native_permissions: decoded.native_permissions,
        skills,
        tools,
    })
}

async fn original_connection(
    db: &mut PgConnection,
    company: Uuid,
    kind: &str,
    id: Uuid,
    local: bool,
) -> AppResult<Uuid> {
    if !local {
        return Ok(id);
    }
    sqlx::query_scalar(
        "SELECT source_connection_id FROM sandbox_connection_stubs WHERE company_id=$1 AND kind=$2 AND connection_id=$3",
    ).bind(company).bind(kind).bind(id).fetch_optional(db).await?
        .ok_or_else(|| document::invalid("an active agent tool has no tracked local connection"))
}

pub(super) async fn interactive_ceiling_on(
    db: &mut PgConnection,
    command: &crate::application::ports::sandbox_setup::FreezeSandboxSetup,
    allowed: AccessLevel,
) -> AppResult<i16> {
    sqlx::query_scalar(
        "SELECT lifecycle.access_level_ceiling::smallint FROM sandbox_companies AS lifecycle
         WHERE lifecycle.source_company_id=$1 AND lifecycle.company_id=$2 AND lifecycle.kind='eval_sandbox'
           AND lifecycle.status='ready' AND lifecycle.expires_at>clock_timestamp() AND lifecycle.access_level_ceiling<=$3",
    ).bind(command.source.as_uuid()).bind(command.sandbox.as_uuid()).bind(allowed.as_i16())
        .fetch_optional(db).await?.ok_or_else(missing)
}

pub(super) async fn sandbox(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    command: &crate::application::ports::sandbox_setup::FreezeSandboxSetup,
    allowed: AccessLevel,
) -> AppResult<Capture> {
    let ceiling = interactive_ceiling_on(tx, command, allowed).await?;
    sandbox_authorized(tx, templates, command, ceiling).await
}

pub(super) async fn sandbox_authorized(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    command: &crate::application::ports::sandbox_setup::FreezeSandboxSetup,
    ceiling: i16,
) -> AppResult<Capture> {
    let company = command.sandbox;
    let root = company::root_on(tx, company).await?;
    let (base, original_root, manifest): (String, String, sqlx::types::Json<crate::application::ports::sandbox_setup::CloneManifest>) = sqlx::query_as(
        "SELECT base_digest,original_root_slug,manifest FROM sandbox_setup_installs WHERE source_company_id=$1 AND company_id=$2",
    ).bind(command.source.as_uuid()).bind(company.as_uuid()).fetch_optional(&mut **tx).await?.ok_or_else(missing)?;
    let mut state = blueprint::read(
        tx,
        company.as_uuid(),
        root,
        templates.catalogue(),
        blueprint::PrincipalProjection::ConfiguredAddresses,
    )
    .await?;
    let mut units: HashMap<Uuid, DepartmentSlug> = state
        .units
        .iter()
        .map(|unit| (unit.department.id.as_uuid(), unit.department.slug.clone()))
        .collect();
    let original_root = DepartmentSlug::from(original_root);
    units.insert(root.as_uuid(), original_root.clone());
    let rows: Vec<(Uuid, Uuid, String, i16, bool)> = sqlx::query_as(
        "SELECT seat.source_principal_id,seat.principal_id,principal.display_label,member.access_level::smallint,
                EXISTS (SELECT 1 FROM department_roles AS role WHERE (role.company_id,role.department_id,role.principal_id)=(member.company_id,member.department_id,member.principal_id) AND role.role='admin')
         FROM sandbox_standins AS seat JOIN principals AS principal ON (principal.company_id,principal.id)=(seat.company_id,seat.principal_id)
         JOIN department_members AS member ON (member.company_id,member.principal_id)=(seat.company_id,seat.principal_id)
         WHERE seat.company_id=$1 AND member.department_id=$2 ORDER BY seat.source_principal_id LIMIT $3",
    ).bind(company.as_uuid()).bind(root.as_uuid()).bind(document::MAX_PEOPLE + 1).fetch_all(&mut **tx).await?;
    let mut addresses = HashMap::new();
    let mut reviewer_origins = HashMap::new();
    let people = rows
        .into_iter()
        .map(|(original, local, label, root_level, root_admin)| {
            reviewer_origins.insert(local, original);
            let original = PrincipalId::new(original);
            let normalized = format!("sandbox-person-{}", original.as_uuid().simple());
            addresses.insert(PrincipalId::new(local), normalized.clone());
            let root_owner = manifest
                .standins
                .iter()
                .any(|entry| entry.source_principal == original && entry.source_root_owner);
            Person {
                original,
                label,
                address: normalized,
                root_level,
                root_owner,
                root_admin,
            }
        })
        .collect();
    // Normalize exact stand-ins before the shared exporter checks its portable grammar.
    for principal in &mut state.principals {
        if let Some(address) = addresses.get(&principal.id) {
            principal.slug = Some(address.clone().into());
        }
    }
    for binding in &mut state.bindings {
        use crate::application::ports::blueprint::LiveBindingForm;
        if matches!(
            binding.form,
            LiveBindingForm::Procedure | LiveBindingForm::Template { .. }
        ) && !binding.superseded
        {
            super::responders::rebase_binding_reviewers_on(
                tx,
                company,
                crate::domain::workflow::VersionId::new(binding.version),
                &mut binding.params,
                |id| {
                    reviewer_origins.get(&id).copied().ok_or_else(|| {
                        document::invalid("an installed binding reviewer has no source mapping")
                    })
                },
            )
            .await?;
        }
    }
    let mut blueprint = export::export(&state)?;
    document::clone_omissions(&blueprint.omitted)?;
    let physical_root = std::mem::replace(&mut blueprint.unit.slug, original_root.clone());
    super::mapping::rewrite_unit(
        &mut blueprint.unit,
        &physical_root,
        &original_root,
        &BTreeMap::new(),
        &mut crate::application::ports::sandbox_setup::CloneManifest::default(),
        false,
    )?;
    let learning = super::learning::capture(tx, company, &units).await?;
    let workflow_ids = super::mapping::installed_workflow_ids(tx, company).await?;
    super::mapping::rewrite_workflows(&mut blueprint.unit, &workflow_ids)?;
    let pins = super::workflow_graph::mapping_on(tx, company, true).await?;
    super::workflow_graph::rebase_children(&mut blueprint.unit, &pins)?;
    super::mapping::rebase_procedure_reviewers(&mut blueprint.unit, &|id| {
        reviewer_origins.get(&id).copied()
    })?;
    blueprint.omitted.clear();
    let bindings = super::binding_setup::indexed(
        super::binding_setup::capture(tx, company, &state, command.actor, false, false).await?,
        &workflow_ids,
    )
    .into_values()
    .collect();
    let stubs = super::stubs::capture(tx, company, &units, false, false).await?;
    let active = capture_active_agents(tx, company, &state, true, false).await?;
    let responders =
        super::responders::capture(tx, company, command.actor, &state, true, false).await?;
    let workflow_graph = super::workflow_graph::capture(
        tx,
        company,
        &state,
        &units,
        &active.selected,
        super::workflow_graph::CaptureMode::Sandbox,
        responders
            .iter()
            .filter(|responder| responder.seat.is_some())
            .map(|responder| responder.pin),
    )
    .await?;
    let (mut assets, _) = super::assets::capture(
        tx,
        company,
        command.actor,
        &state,
        &[],
        active.skill_history,
    )
    .await?;
    if let Some(selected) = super::assets::installed_knowledge(tx, company, &units, ceiling).await?
    {
        assets.insert("knowledge".to_owned(), selected);
    }
    if let Some(seeds) = super::seeds::capture(tx, company, &units, ceiling).await? {
        assets.insert("memory_seed".to_owned(), seeds);
    }
    Capture::new(
        SetupDocument {
            format: document::VERSION,
            source: command.source,
            ceiling,
            base_blueprint_digest: base,
            blueprint,
            people,
            stubs,
            agents: active.selected,
            learning,
            bindings,
            responders,
            workflow_graph,
            inherited_losses: document::carry_losses(Vec::new(), manifest.omissions.clone()),
            assets: BTreeMap::new(),
        },
        assets,
    )
}
