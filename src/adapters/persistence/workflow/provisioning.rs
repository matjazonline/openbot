//! Built-in provisioning (p08 D2): the action authority, the local effect, the requester rule
//! and `provision_on`, the one-transaction assistant setup the `create_agent` tool and
//! the "Create assistant channel" command share.
//!
//! Lock order: requester/run-owner accounts precede company authorization on both tool and
//! command paths. Current membership and source checks guard the atomic local resource writes.
//! No existing channel, schedule or occurrence is touched; no network work runs under these locks.
#[path = "provisioning_agent.rs"]
mod agent;
use agent::provision_agent_on;
#[path = "provisioning_blueprint.rs"]
mod blueprint;
pub(in crate::adapters::persistence) use blueprint::{
    CarriedWrite, DeskBinding, ProcedureWrite, Responder, TemplateCopy, binding_state_on,
    carried_procedure_on, configure_binding_on, extract_published_procedure_audit_on,
    provision_responder_on, publish_draft_on as publish_learning_draft_on, publish_procedure_on,
    publish_template_copy_on, republish_responder_on, set_binding_active_on,
};
#[path = "provisioning_blueprint_tools.rs"]
mod blueprint_tools;
pub use blueprint_tools::PostgresBlueprintProposals;
pub(in crate::adapters::persistence::workflow) use blueprint_tools::run_unit_on;
#[path = "provisioning_builder.rs"]
mod builder;
#[path = "provisioning_department.rs"]
mod department;
#[path = "provisioning_directory.rs"]
mod directory;
use builder::create_agent_on;
pub(crate) use department::{
    department_desk_key, follow_department_lead_on, provision_department_desk_on,
};
#[path = "provisioning_native.rs"]
mod native;
#[cfg(test)]
pub(in crate::adapters::persistence) use blueprint::oversized;
pub(in crate::adapters::persistence) use native::{reply_params_on, reply_source};
#[path = "provisioning_room.rs"]
mod room;
pub(crate) use native::NativeWorkflow as AgentWorkflow;
use native::provision_on;
pub(crate) use native::{AgentWorkflowOwner, ProvisionedAssistant, provision_agent_workflow_on};
pub(crate) use room::{follow_direct_binding_on, provision_room_member_on, set_room_actor_on};

use super::action_dispatch::{LockedActionAuthority, SqlActionAuthority, SqlLocalAction};
use super::http::begin_http;
use super::http::runtime::{context, facts};
use super::*;
use crate::adapters::persistence::channel::{
    insert_channel_row_on, insert_desk_addresses, write_channel_email_binding,
};
use crate::application::ports::channel::ChannelWrite;
use crate::application::use_cases::agent::{AgentWrite, model_allowed};
use crate::application::workflow::actions::*;
use crate::application::workflow::binding::{ResourceReadiness, ResourceStatus};
use crate::application::workflow::compiler::{
    SourceDecoder, SourceEncoder, rebase_workflow_id, retarget_agent,
};
use crate::application::workflow::provisioning::*;
use crate::entities::creation::CreationProvenance;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// A current person manager may enter the exact trusted provisioning built-in. Effects
/// separately authorize the genuine requester against their actual per-kind target.
pub struct ProvisioningActionAuthority;
#[async_trait]
impl SqlActionAuthority for ProvisioningActionAuthority {
    async fn lock_current(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        authority: &ActionRunAuthority,
    ) -> AppResult<LockedActionAuthority> {
        let request = authority.action.request();
        if provisioning_target(&request.target)? != request.scope.company.as_uuid() {
            return Err(missing());
        }
        super::management::authorize_target_on(
            tx,
            request.scope.company,
            authority.actor,
            crate::application::ports::administration::ManagementTarget::AnyUnit,
        )
        .await?;
        let kind =
            ProvisioningKind::parse(request.contract.contract.name.as_str()).ok_or_else(missing)?;
        Ok(LockedActionAuthority {
            resource: provisioning_status(request.scope.company)?,
            policy: CurrentActionPolicy {
                tool: builtin_provisioning_snapshot(request.scope.company, kind)?,
                // The trusted side's answer, which no stored binding can lower (p05 D1.1).
                approval_required: kind.requires_approval(),
            },
        })
    }
}

fn provisioning_status(company: CompanyId) -> AppResult<ResourceStatus> {
    Ok(ResourceStatus {
        id: RuntimeResourceId::new(company.as_uuid()),
        company_id: company,
        kind: TypeName::parse(PROVISIONING).map_err(|_| invalid())?,
        supported_contracts: [
            LIST_COMPANY_AGENTS,
            CREATE_AGENT,
            CREATE_DESK_FOR_AGENT,
            READ_UNIT_BLUEPRINT,
            PLAN_BLUEPRINT,
            APPLY_BLUEPRINT,
        ]
        .into_iter()
        .map(|name| TypeName::parse(name).map_err(|_| invalid()))
        .collect::<AppResult<BTreeSet<_>>>()?,
        authorized: true,
        readiness: ResourceReadiness::Ready,
    })
}

fn provisioning_target(target: &ActionTarget) -> AppResult<Uuid> {
    match target {
        ActionTarget::Local {
            resource,
            resource_kind,
        } if resource_kind.as_str() == PROVISIONING => Ok(*resource),
        _ => Err(missing()),
    }
}

#[async_trait]
impl ProvisioningPreparation for PostgresPersistence {
    /// The frozen request for one call; the trusted built-in must be in the run's bundle.
    async fn provisioning_tool_request(
        &self,
        scope: ActionScope,
        call: &ProvisioningToolCall,
    ) -> AppResult<ActionRequest> {
        if matches!(
            call.origin,
            crate::application::agent::ToolCallOrigin::ChannelFinal(_)
        ) {
            return Err(missing());
        }
        let mut tx = begin_http(self).await?;
        let facts = facts(&mut tx, scope).await?;
        if let crate::application::agent::ToolCallOrigin::Agent(origin) = call.origin {
            let request = super::agent_origin::request_on(
                &mut tx,
                scope,
                &facts,
                origin,
                &call.call,
                call.arguments.clone(),
            )
            .await?;
            if request.operation_key.as_str() != call.kind.name() {
                return Err(missing());
            }
            tx.commit().await?;
            return Ok(request);
        }
        super::agent_origin::require_workflow_origin(&mut tx, scope, &facts.bundle).await?;
        let kind = call.kind;
        let arguments = call.arguments.clone();
        let tool = facts
            .bundle
            .snapshots()
            .tools
            .iter()
            .find(|tool| {
                tool.contract.name.as_str() == kind.name() && tool.contract.connection.is_none()
            })
            .cloned()
            .ok_or_else(missing)?;
        if !is_trusted_provisioning_snapshot(&tool)? {
            return Err(missing());
        }
        let request = ActionRequest {
            scope,
            operation_key: tool.contract.name.clone(),
            target: ActionTarget::Local {
                resource: scope.company.as_uuid(),
                resource_kind: TypeName::parse(PROVISIONING).map_err(|_| invalid())?,
            },
            contract: tool,
            arguments,
            context: context(&facts),
        };
        tx.commit().await?;
        Ok(request)
    }
}

/// What this deployment provisions with: the shipped templates and refused step kinds the
/// workflow is compiled against, and the domain channel addresses are on (`APP_DOMAIN_NAME`).
#[derive(Clone)]
pub struct ProvisioningDeployment {
    catalogue: Arc<TemplateCatalogue>,
    refused_kinds: &'static [&'static str],
    app_domain: String,
    /// How long a blueprint apply may hold the company row (plan 10 p05, 10B-C006).
    hold: crate::adapters::persistence::blueprint_apply::HoldLimits,
}
impl ProvisioningDeployment {
    pub fn new(
        catalogue: Arc<TemplateCatalogue>,
        refused_kinds: &'static [&'static str],
        app_domain: impl Into<String>,
    ) -> Self {
        Self {
            catalogue,
            refused_kinds,
            app_domain: app_domain.into(),
            hold: crate::adapters::persistence::blueprint_apply::HoldLimits::PRODUCTION,
        }
    }
    /// The test suite's hold: debug builds under parallel load are several times slower, and
    /// the production bound is held by the serial `blueprint_apply_hold_` tests (10B-C006 item 8).
    #[cfg(test)]
    pub fn with_suite_hold(mut self) -> Self {
        self.hold = crate::adapters::persistence::blueprint_apply::HoldLimits::SUITE;
        self
    }
    /// A hold of the test's choosing, for the serial action-path hold test (B2-R1-F1).
    #[cfg(test)]
    pub fn with_hold(
        mut self,
        limits: crate::adapters::persistence::blueprint_apply::HoldLimits,
    ) -> Self {
        self.hold = limits;
        self
    }
    pub fn hold_limits(&self) -> crate::adapters::persistence::blueprint_apply::HoldLimits {
        self.hold
    }
    pub fn catalogue(&self) -> &TemplateCatalogue {
        &self.catalogue
    }
    pub fn refused_kinds(&self) -> &'static [&'static str] {
        self.refused_kinds
    }
    /// What the blueprint use cases plan against (plan 10 p04): the catalogue, and the step kinds
    /// provisioning refuses, which carried procedures are compiled with.
    pub fn blueprint(&self) -> crate::application::blueprint::BlueprintDeployment {
        crate::application::blueprint::BlueprintDeployment {
            catalogue: Arc::clone(&self.catalogue),
            refused_kinds: self.refused_kinds,
        }
    }
}

/// The first production `SqlLocalAction` (p08 D2.2a). Every write uses the action transaction,
/// so the effect, its marker and its receipt commit together.
pub struct ProvisioningEffects {
    templates: ProvisioningDeployment,
    /// A blueprint apply cancels its own statement at its hold's end on another connection.
    pool: sqlx::PgPool,
}
impl ProvisioningEffects {
    pub fn new(templates: ProvisioningDeployment, pool: sqlx::PgPool) -> Self {
        Self { templates, pool }
    }
}

#[async_trait]
impl SqlLocalAction for ProvisioningEffects {
    async fn apply(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        action: &FrozenAction,
        subject: &ApprovalSubject,
        window: super::action_dispatch::EffectWindow,
    ) -> AppResult<Value> {
        let request = action.request();
        let company = request.scope.company;
        let kind =
            ProvisioningKind::parse(request.contract.contract.name.as_str()).ok_or_else(missing)?;
        // Each blueprint tool authorizes on its own unit, or as the approver (D1.2, D1.4).
        if kind.is_blueprint() {
            return Box::pin(blueprint_tools::effect_on(
                tx,
                &self.templates,
                &self.pool,
                action,
                subject,
                window,
            ))
            .await;
        }
        let requester = match requester_on(tx, request.scope).await? {
            Some(requester) => requester,
            None => return Ok(ProvisioningRefusal::Forbidden.tool_error()),
        };
        if let Err(refusal) = authorize_requester(tx, company, requester).await? {
            return Ok(refusal.tool_error());
        }
        match kind {
            ProvisioningKind::ListAgents => {
                directory::list_on(tx, &self.templates, company, requester, &request.arguments)
                    .await
            }
            ProvisioningKind::CreateAgent => {
                let spec = CreateAgent::parse(&request.arguments)?;
                // Boxed: creation descends into publication and template compilation.
                Ok(
                    match Box::pin(create_agent_on(
                        tx,
                        &self.templates,
                        company,
                        requester,
                        &spec,
                        subject.invocation.as_uuid(),
                    ))
                    .await?
                    {
                        Ok(created) => created,
                        Err(refusal) => refusal.tool_error(),
                    },
                )
            }
            ProvisioningKind::CreateDeskForAgent => {
                match super::management::authorize_target_on(
                    tx,
                    company,
                    requester,
                    crate::application::ports::administration::ManagementTarget::Root,
                )
                .await
                {
                    Ok(_) => {}
                    Err(AppError::NotFound(_)) => {
                        return Ok(ProvisioningRefusal::Forbidden.tool_error());
                    }
                    Err(error) => return Err(error),
                }
                let spec = CreateDeskForAgent::parse(&request.arguments)?;
                let provisioning = Provisioning {
                    company,
                    requester,
                    agent_slug: spec.agent_slug,
                    channel_slug: spec.channel_slug,
                    channel_name: spec.channel_name,
                    reply_mode: spec.reply_mode,
                    steps: spec.steps,
                    key: ProvisioningKey::invocation(subject.invocation.as_uuid()),
                };
                Ok(
                    match Box::pin(provision_guarded(tx, &self.templates, &provisioning)).await? {
                        Ok(created) => created.to_json(),
                        Err(refusal) => refusal.tool_error(),
                    },
                )
            }
            ProvisioningKind::ReadUnitBlueprint
            | ProvisioningKind::PlanBlueprint
            | ProvisioningKind::ApplyBlueprint => Err(missing()),
        }
    }
}

/// The requester's own owner/admin check, on its member and principal rows (`FOR SHARE` through
/// commit). Its not-found answer is the refusal; any other error propagates (F046).
async fn authorize_requester(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    requester: WorkflowActor,
) -> AppResult<Provisioned<()>> {
    match super::management::authorize_target_on(
        tx,
        company,
        requester,
        crate::application::ports::administration::ManagementTarget::AnyUnit,
    )
    .await
    {
        Ok(_) => Ok(Ok(())),
        Err(AppError::NotFound(_)) => Ok(Err(ProvisioningRefusal::Forbidden)),
        Err(error) => Err(error),
    }
}

/// Who asked for this run (p08 D2.2, F037, F048), from the root run's stored admission source:
///
/// - a message root: the triggering message's person author, only when its intent's origin is
///   `application` (signed in; email authenticates a domain, not a member);
/// - a manual or scheduled root: the root's actor (the authenticated caller, or the binding
///   run-as captured on the occurrence);
/// - a child: its root's requester.
///
/// Anything else (a root deeper than 64 levels, a source of another kind, a message root without
/// its intent) has no requester, and provisioning is forbidden.
pub(super) async fn requester_on(
    tx: &mut PgConnection,
    scope: ActionScope,
) -> AppResult<Option<WorkflowActor>> {
    #[derive(sqlx::FromRow)]
    struct RootRequester {
        id: Uuid,
        actor: Uuid,
        trigger: Uuid,
    }
    let root: Option<RootRequester> = sqlx::query_as(
        "WITH RECURSIVE chain(id, parent, actor, trigger, depth) AS ( \
           SELECT id, parent_run_id, actor_id, trigger_id, 0 FROM workflow_runs \
           WHERE company_id = $1 AND id = $2 \
           UNION ALL \
           SELECT run.id, run.parent_run_id, run.actor_id, run.trigger_id, chain.depth + 1 \
           FROM workflow_runs AS run JOIN chain ON run.company_id = $1 AND run.id = chain.parent \
           WHERE chain.depth < 64) \
         SELECT id, actor, trigger FROM chain WHERE parent IS NULL",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_optional(&mut *tx)
    .await?;
    let Some(root) = root else {
        return Ok(None);
    };
    let sources: Vec<String> = sqlx::query_scalar(
        "SELECT source_key FROM workflow_admissions WHERE company_id = $1 AND run_id = $2 LIMIT 2",
    )
    .bind(scope.company.as_uuid())
    .bind(root.id)
    .fetch_all(&mut *tx)
    .await?;
    let [source] = sources.as_slice() else {
        return Ok(None);
    };
    match requester_source(source) {
        RequesterSource::RootActor => Ok(Some(WorkflowActor::authenticated(root.actor)?)),
        RequesterSource::None => Ok(None),
        RequesterSource::Message(message) => {
            let author: Option<Uuid> = sqlx::query_scalar(
                "SELECT principal.user_id FROM workflow_message_intents AS intent \
                 JOIN messages AS message ON message.company_id = intent.company_id \
                   AND message.id = intent.message_id \
                 JOIN principals AS principal ON principal.company_id = message.company_id \
                   AND principal.id = message.author_principal_id \
                 WHERE intent.company_id = $1 AND intent.id = $2 AND intent.message_id = $3 \
                   AND intent.origin = 'application' AND principal.kind = 'person'",
            )
            .bind(scope.company.as_uuid())
            .bind(root.trigger)
            .bind(message)
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
            author.map(WorkflowActor::authenticated).transpose()
        }
    }
}

/// Whom a root's stored admission source (`SourceKey`, `v1:` + JSON) makes the requester.
#[derive(Debug, PartialEq, Eq)]
enum RequesterSource {
    /// Manual or scheduled: the root's actor.
    RootActor,
    /// The triggering message, whose author counts only from the app.
    Message(Uuid),
    /// Any other or unreadable source: nobody (fail closed).
    None,
}
fn requester_source(source_key: &str) -> RequesterSource {
    let Some(source) = source_key
        .strip_prefix("v1:")
        .and_then(|source| serde_json::from_str::<Value>(source).ok())
    else {
        return RequesterSource::None;
    };
    match source.as_array().map(Vec::as_slice) {
        Some([kind, _]) if kind == "manual" => RequesterSource::RootActor,
        Some([kind, _, _]) if kind == "schedule" => RequesterSource::RootActor,
        Some([kind, first, second])
            if matches!(kind.as_str(), Some("webhook" | "change_watch"))
                && first
                    .as_str()
                    .and_then(|id| Uuid::parse_str(id).ok())
                    .is_some()
                && second
                    .as_str()
                    .and_then(|id| Uuid::parse_str(id).ok())
                    .is_some() =>
        {
            RequesterSource::RootActor
        }
        Some([kind, message]) if kind == "message" => message
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
            .map_or(RequesterSource::None, RequesterSource::Message),
        _ => RequesterSource::None,
    }
}

/// Every enabled model of a connection that has a key, default connection first, each in the
/// order the connection stores them.
pub(crate) async fn ready_models_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
) -> AppResult<Vec<(String, String)>> {
    let connections: Vec<(String, Vec<String>)> = sqlx::query_as(
        "SELECT connection.provider, connection.models FROM company_model_connections AS connection \
         JOIN departments AS unit ON unit.company_id = connection.company_id \
          AND unit.id = connection.unit_id \
         WHERE connection.company_id = $1 AND connection.api_key IS NOT NULL \
         ORDER BY (unit.is_root AND connection.default_for_unit) DESC, connection.provider",
    )
    .bind(company.as_uuid())
    .fetch_all(&mut **tx)
    .await?;
    Ok(connections
        .into_iter()
        .flat_map(|(provider, models)| {
            models
                .into_iter()
                .map(move |model| (provider.clone(), model))
        })
        .collect())
}

/// The seed every provisioned id derives from: the action invocation for the tool, or the
/// company and client command key for the UI command (D2.3 step 7).
pub(crate) struct ProvisioningKey([u8; 32]);
impl ProvisioningKey {
    fn agent(agent: Uuid) -> Self {
        Self(
            Sha256::digest([b"principal.default.workflow:".as_slice(), agent.as_bytes()].concat())
                .into(),
        )
    }
    /// One member binding per agent and room, reused on every re-add (09R-P03-D1 D1.3).
    fn room_member(agent: Uuid, room: Uuid) -> Self {
        Self(
            Sha256::digest(
                [
                    b"p09.room.member.binding:".as_slice(),
                    agent.as_bytes(),
                    room.as_bytes(),
                ]
                .concat(),
            )
            .into(),
        )
    }
    fn invocation(invocation: Uuid) -> Self {
        Self(
            Sha256::digest([b"p08.provisioning.tool:".as_slice(), invocation.as_bytes()].concat())
                .into(),
        )
    }
    fn command(company: CompanyId, command_key: &str) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"p08.provisioning.command:");
        hasher.update(company.as_uuid().as_bytes());
        hasher.update(command_key.as_bytes());
        Self(hasher.finalize().into())
    }
    /// `UUIDv8(SHA-256("p08.provisioning" ‖ seed ‖ role))`.
    fn id(&self, role: &str) -> Uuid {
        let digest =
            Sha256::digest([b"p08.provisioning".as_slice(), &self.0, role.as_bytes()].concat());
        let mut bytes = [0_u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        // RFC 9562 version 8 (custom), variant 10, as the manual trigger id.
        bytes[6] = (bytes[6] & 0x0f) | 0x80;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        Uuid::from_bytes(bytes)
    }
}

pub(crate) struct Provisioning {
    pub company: CompanyId,
    pub requester: WorkflowActor,
    /// The existing company agent the desk's workflow answers with: a new agent is created
    /// first, through company-agent creation (01DEP-P03-D1).
    pub agent_slug: String,
    pub channel_slug: String,
    pub channel_name: String,
    pub reply_mode: ReplyMode,
    /// What the workflow adds to its reply mode's steps.
    pub steps: Vec<CustomStep>,
    pub key: ProvisioningKey,
}

/// `provision_on` in a savepoint (D2.2a). A refusal rolls the savepoint back and is returned. On
/// an error, the savepoint is rolled back and the slugs are checked again: a slug that another
/// creator (one not holding the company lock) took meanwhile is the conflict refusal; anything
/// else propagates, so the caller's whole transaction rolls back (F046).
pub(crate) async fn provision_guarded(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    provisioning: &Provisioning,
) -> AppResult<Provisioned<ProvisionedAssistant>> {
    let mut savepoint = sqlx::Acquire::begin(&mut **tx).await?;
    match provision_on(&mut savepoint, templates, provisioning).await {
        Ok(Ok(provisioned)) => {
            savepoint.commit().await?;
            Ok(Ok(provisioned))
        }
        Ok(Err(refusal)) => {
            savepoint.rollback().await?;
            Ok(Err(refusal))
        }
        Err(error) => {
            savepoint.rollback().await?;
            match taken_slug(tx, provisioning.company, &provisioning.channel_slug).await? {
                Some(refusal) => Ok(Err(refusal)),
                None => Err(error),
            }
        }
    }
}

/// The conflict refusal when an address is already taken in the company: by a desk (aliases
/// included), a person or an agent.
async fn taken_slug(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    channel_slug: &str,
) -> AppResult<Option<ProvisioningRefusal>> {
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM addresses WHERE company_id = $1 AND slug = $2)",
    )
    .bind(company.as_uuid())
    .bind(channel_slug.trim().to_lowercase())
    .fetch_one(&mut **tx)
    .await?;
    Ok(taken.then(|| {
        ProvisioningRefusal::Conflict(format!(
            "The address '{}' is already used by a desk in this company",
            channel_slug.trim()
        ))
    }))
}

/// Provision an assistant: the agent (new), a team channel, the reply-mode workflow and its
/// active binding, all as the requester, on the caller's transaction (D2.3). The caller holds
/// the company lock and has authorized the requester.
/// The Builder's spec as an agent write: an explicit model the company can run, grantable tools
/// and the company's skills by exact slug. Its refusals are the deterministic validations.
async fn agent_write(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    spec: &CreateAgent,
    created_by: &CreationProvenance,
) -> AppResult<Provisioned<AgentWrite>> {
    let ready: Vec<_> = ready_models_on(tx, company)
        .await?
        .into_iter()
        .map(
            |(provider, model)| crate::entities::company::CompanyModelConnection {
                id: Uuid::nil(),
                unit_id: Uuid::nil(),
                unit_name: String::new(),
                in_root: false,
                provider: provider.into(),
                models: vec![model.into()],
                is_default: false,
                has_api_key: true,
            },
        )
        .collect();
    if !model_allowed(&ready, &spec.provider, &spec.model) {
        return Ok(Err(ProvisioningRefusal::Invalid(format!(
            "Model '{}' of provider '{}' is not enabled with a key in this company",
            spec.model, spec.provider
        ))));
    }
    let mut tools = Vec::with_capacity(spec.tools.len());
    for name in &spec.tools {
        let Ok(name) = TypeName::parse(name) else {
            return Ok(Err(ProvisioningRefusal::Invalid(format!(
                "'{name}' is not a tool name"
            ))));
        };
        // An agent never grants the tools that create agents or read other runs (fix-review
        // D1.2): `create_agent` never parks for a person, so nobody would review the grant.
        if is_builtin_provisioning_tool(name.as_str())
            || crate::entities::agent_capability::AgentBuiltinTool::parse(name.as_str())
                .is_some_and(|tool| tool.is_withheld_from_agents())
        {
            return Ok(Err(ProvisioningRefusal::Invalid(format!(
                "{name} cannot be granted to a created agent"
            ))));
        }
        if !tools.contains(&name) {
            tools.push(name);
        }
    }
    // The created agent's placement decides what it may use (Plan07 decision d): skills and
    // tools named in the spec resolve only within that department's reach (the root's when the
    // spec names none), so another unit's same slug reads as absent.
    let placement: Option<Uuid> = match &spec.department {
        Some(slug) => {
            sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND slug = $2")
                .bind(company.as_uuid())
                .bind(slug)
                .fetch_optional(&mut **tx)
                .await?
        }
        None => None,
    };
    if !super::super::company_agent::model_in_reach_on(tx, company, placement, &spec.provider)
        .await?
    {
        return Ok(Err(ProvisioningRefusal::Invalid(format!(
            "Model '{}' of provider '{}' belongs to a department outside the agent's department",
            spec.model, spec.provider
        ))));
    }
    let mut skill_ids = Vec::with_capacity(spec.skills.len());
    for slug in &spec.skills {
        let id: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM skills WHERE company_id = $1 AND slug = $2 \
             AND unit_reaches($1, COALESCE($3, (SELECT id FROM departments \
                 WHERE company_id = $1 AND is_root)), unit_id) FOR KEY SHARE",
        )
        .bind(company.as_uuid())
        .bind(slug)
        .bind(placement)
        .fetch_optional(&mut **tx)
        .await?;
        match id {
            Some(id) if !skill_ids.contains(&id) => skill_ids.push(id),
            Some(_) => {}
            None => {
                return Ok(Err(ProvisioningRefusal::Invalid(format!(
                    "No skill named '{slug}' exists in this company"
                ))));
            }
        }
    }
    Ok(Ok(AgentWrite {
        name: spec.name.clone(),
        slug: spec.slug.clone(),
        provider: Some(spec.provider.clone()),
        model: Some(spec.model.clone()),
        system_prompt: Some(spec.system_prompt.clone()),
        description: spec.description.clone(),
        tool_bindings: Some(
            super::super::agent_binding_selection::resolve_bindings_in_reach_on(
                tx,
                company.as_uuid(),
                None,
                &tools,
                placement,
            )
            .await?,
        ),
        skill_ids,
        created_by: Some(created_by.clone()),
        ..AgentWrite::default()
    }))
}

/// A team channel (never public, P08-Q4) on the company's channel defaults. The assistant's
/// agent answers it through the workflow binding published next, not through the channel.
async fn channel_write(
    tx: &mut Transaction<'_, Postgres>,
    provisioning: &Provisioning,
    created_by: &CreationProvenance,
) -> AppResult<ChannelWrite> {
    let add_3rd_party: bool =
        sqlx::query_scalar("SELECT default_add_3rd_party FROM companies WHERE id = $1")
            .bind(provisioning.company.as_uuid())
            .fetch_one(&mut **tx)
            .await?;
    Ok(ChannelWrite {
        name: provisioning.channel_name.clone(),
        slug: provisioning.channel_slug.clone(),
        participant_emails: None,
        enabled: true,
        add_3rd_party,
        created_by: Some(created_by.clone()),
        ..ChannelWrite::default()
    })
}

/// Compile the draft against the message built-ins and the agents captured on this transaction.
/// The capture's and the compiler's refusals are deterministic validations (`BadRequest` and
/// diagnostics), so they are the refusal; every other error propagates.
async fn compiled(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    decoder: &impl SourceDecoder,
    draft: &CompanyWorkflowDraft,
    version: VersionId,
) -> AppResult<Provisioned<PublishedBundle>> {
    let decoded = match decoder.decode(draft.source()) {
        Ok(decoded) => decoded,
        Err(diagnostic) => {
            return Ok(Err(ProvisioningRefusal::Invalid(
                diagnostic.message.to_string(),
            )));
        }
    };
    // As the production directory nests them: the message built-ins (the caller holds the
    // company lock and authorized the requester), then the agents. Provisioned templates select
    // no HTTP or MCP operation and call no child.
    let mut captured = super::step_builtins::dependencies(draft.company())?;
    let selection = match super::agent_publication::agent_selection(draft) {
        Ok(selection) => selection,
        Err(AppError::BadRequest(message)) => {
            return Ok(Err(ProvisioningRefusal::Invalid(message)));
        }
        Err(error) => return Err(error),
    };
    if let Some(selection) = selection {
        match super::agent_publication::capture_agents_on(
            tx,
            draft.company(),
            &selection,
            &std::collections::BTreeSet::new(),
            &mut captured,
        )
        .await
        {
            Ok(()) => {}
            Err(AppError::BadRequest(message)) => {
                return Ok(Err(ProvisioningRefusal::Invalid(message)));
            }
            Err(error) => return Err(error),
        }
    }
    match compile_bundle(decoded, draft, version, captured, templates.refused_kinds) {
        Ok(bundle) => Ok(Ok(bundle)),
        Err(LifecycleError::Validation(diagnostic)) => Ok(Err(ProvisioningRefusal::Invalid(
            diagnostic.message.to_string(),
        ))),
        Err(LifecycleError::Application(error)) => Err(error),
    }
}

/// The address format the `agents_slug_format` and `addresses_slug_format` constraints hold
/// (`^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$`), checked before the insert so a model-supplied slug is
/// refused rather than failing the action.
fn malformed(noun: &str, slug: &str) -> Option<ProvisioningRefusal> {
    let bytes = slug.as_bytes();
    let edge = |byte: &u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    let valid = bytes.first().is_some_and(edge)
        && bytes.last().is_some_and(edge)
        && bytes.iter().all(|byte| edge(byte) || *byte == b'-');
    (!valid).then(|| {
        ProvisioningRefusal::Invalid(format!(
            "The {noun} '{slug}' must use lowercase letters, digits and inner hyphens"
        ))
    })
}

/// A pure validator's refusal (`normalize`): its message is the reason.
fn refused(error: AppError) -> ProvisioningRefusal {
    ProvisioningRefusal::Invalid(match error {
        AppError::BadRequest(message) => message,
        other => other.to_string(),
    })
}

fn lifecycle_error(error: LifecycleError) -> AppError {
    match error {
        LifecycleError::Application(error) => error,
        LifecycleError::Validation(diagnostic) => AppError::Internal(format!(
            "Provisioned workflow failed a lifecycle check: {}",
            diagnostic.message
        )),
    }
}

/// "Create assistant channel" over the shared provisioning (D2.4): one transaction under the
/// company lock that reads the command record first, provisions with the existing agent, and
/// records the result with the request digest.
pub struct AssistantChannelService {
    persistence: PostgresPersistence,
    templates: ProvisioningDeployment,
}
impl AssistantChannelService {
    pub fn new(persistence: PostgresPersistence, templates: ProvisioningDeployment) -> Self {
        Self {
            persistence,
            templates,
        }
    }
}

#[async_trait]
impl AssistantChannels for AssistantChannelService {
    async fn create_assistant_channel(
        &self,
        company: CompanyId,
        caller: WorkflowActor,
        request: AssistantChannelRequest,
    ) -> AppResult<Provisioned<Value>> {
        let mut tx = self.persistence.pool().begin().await?;
        sqlx::query_scalar::<_, Uuid>("SELECT id FROM users WHERE id=$1 FOR SHARE")
            .bind(caller.user_id())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(missing)?;
        super::authority::authorize_company_admin(&mut tx, company, caller).await?;
        let result =
            assistant_channel_on(&mut tx, &self.templates, company, caller, request).await?;
        if result.is_ok() {
            tx.commit().await?;
        } else {
            tx.rollback().await?;
        }
        Ok(result)
    }

    async fn assistant_channel_result(
        &self,
        company: CompanyId,
        caller: WorkflowActor,
        command_key: &str,
    ) -> AppResult<Option<Value>> {
        Ok(sqlx::query_scalar(
            "SELECT command.result FROM workflow_provisioning_commands AS command \
             JOIN companies AS company ON company.id = command.company_id \
             WHERE command.company_id = $1 AND command.command_key = $2 \
               AND (company.user_id = $3 OR EXISTS (SELECT 1 FROM membership_of($3, $1) AS member WHERE true \
                      AND member.role = 'admin'))",
        )
        .bind(company.as_uuid())
        .bind(command_key)
        .bind(caller.user_id())
        .fetch_optional(self.persistence.pool())
        .await?)
    }
}

/// Same command/replay operation inside a caller-owned, company-locked transaction.
pub(crate) async fn assistant_channel_on(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    company: CompanyId,
    caller: WorkflowActor,
    request: AssistantChannelRequest,
) -> AppResult<Provisioned<Value>> {
    if request.command_key.is_empty() || request.command_key.len() > MAX_COMMAND_KEY_BYTES {
        return Err(AppError::BadRequest(
            "A command key of 1 to 128 bytes is required".into(),
        ));
    }
    let digest = format!(
        "{:x}",
        Sha256::digest(
            json!({
                "caller": caller.user_id(),
                "agent_slug": request.agent_slug,
                "channel_slug": request.channel_slug,
                "channel_name": request.channel_name,
                "reply_mode": request.reply_mode.as_str(),
            })
            .to_string()
        )
    );
    let stored: Option<(String, Value)> = sqlx::query_as(
        "SELECT request_digest, result FROM workflow_provisioning_commands \
             WHERE company_id = $1 AND command_key = $2",
    )
    .bind(company.as_uuid())
    .bind(&request.command_key)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some((stored, result)) = stored {
        if stored != digest {
            return Err(AppError::Conflict(
                "This command key was already used for a different request".into(),
            ));
        }
        return Ok(Ok(result));
    }
    let provisioning = Provisioning {
        company,
        requester: caller,
        agent_slug: request.agent_slug,
        channel_slug: request.channel_slug,
        channel_name: request.channel_name,
        reply_mode: request.reply_mode,
        steps: vec![],
        key: ProvisioningKey::command(company, &request.command_key),
    };
    let provisioned = match provision_guarded(tx, templates, &provisioning).await? {
        Ok(provisioned) => provisioned.to_json(),
        Err(refusal) => {
            return Ok(Err(refusal));
        }
    };
    sqlx::query(
            "INSERT INTO workflow_provisioning_commands \
             (company_id, command_key, request_digest, actor_id, result) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(company.as_uuid())
        .bind(&request.command_key)
        .bind(&digest)
        .bind(caller.user_id())
        .bind(&provisioned)
        .execute(&mut **tx)
        .await?;
    Ok(Ok(provisioned))
}

#[cfg(test)]
mod tests {
    use super::super::admission_binding::SourceKey;
    use super::*;
    use crate::domain::workflow::{
        ChangeWatchPollId, ChangeWatcherId, ScheduleId, ScheduleOccurrenceId, TriggerSource,
        WebhookDeliveryId, WebhookTriggerId,
    };

    fn key(source: TriggerSource) -> String {
        let company = CompanyId::new(Uuid::from_u128(1));
        let trigger = TriggerRef::new(company, TriggerId::new(Uuid::from_u128(2)), source).unwrap();
        SourceKey::from_trigger(&trigger).as_str().to_owned()
    }

    /// F048: every source admission writes maps to its requester rule, and anything else is
    /// nobody.
    #[test]
    fn requester_source_matches_each_stored_admission_source() {
        let message = Uuid::from_u128(3);
        assert_eq!(
            requester_source(&key(TriggerSource::Manual)),
            RequesterSource::RootActor
        );
        assert_eq!(
            requester_source(&key(TriggerSource::Schedule {
                schedule_id: ScheduleId::new(Uuid::from_u128(4)),
                occurrence_id: ScheduleOccurrenceId::new(Uuid::from_u128(5)),
            })),
            RequesterSource::RootActor
        );
        assert_eq!(
            requester_source(&key(TriggerSource::Webhook {
                trigger_id: WebhookTriggerId::new(Uuid::from_u128(6)),
                delivery_id: WebhookDeliveryId::new(Uuid::from_u128(7)),
            })),
            RequesterSource::RootActor
        );
        assert_eq!(
            requester_source(&key(TriggerSource::ChangeWatch {
                watcher_id: ChangeWatcherId::new(Uuid::from_u128(8)),
                poll_id: ChangeWatchPollId::new(Uuid::from_u128(9)),
            })),
            RequesterSource::RootActor
        );
        assert_eq!(
            requester_source(&key(TriggerSource::Message {
                message_id: crate::entities::message::CanonicalMessageId::new(message),
            })),
            RequesterSource::Message(message)
        );
        for unknown in [
            // A child is never a root, so its own source names nobody.
            "v1:[\"child\",\"r\",\"e\",\"s\",null,1]",
            "v1:[\"webhook\",\"x\"]",
            "v1:[\"manual\"]",
            "v1:[\"message\",\"not-a-uuid\"]",
            "v2:[\"manual\",\"x\"]",
            "v1:{\"manual\":1}",
            "",
        ] {
            assert_eq!(
                requester_source(unknown),
                RequesterSource::None,
                "{unknown}"
            );
        }
    }
}
