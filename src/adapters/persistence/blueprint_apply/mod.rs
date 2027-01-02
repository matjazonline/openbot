//! Apply a planned blueprint in one transaction (plan 10 p03, gate `10B-P03-D1` r2).
//!
//! Under the department-write prefix (actor account, company row, the actor's principal), the
//! document is planned again; a digest other than the one previewed is stale. The steps then run
//! in plan order inside a savepoint, each through the owner of that write, which checks the
//! actor's authority itself. Any refusal rolls the savepoint back, so a setup is applied whole or
//! not at all; success records one `blueprint_applications` row whose id every administration
//! event of the apply carries.
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::time::Instant;

use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use super::workflow::provisioning::ProvisioningDeployment;
use crate::app_error::{AppError, AppResult};
use crate::application::blueprint::operation::{
    ChangePlan, ChannelRef, Operation, PrincipalRef, SkillRef, UnitRef,
};
use crate::application::blueprint::plan;
use crate::application::ports::administration::ManagementTarget;
use crate::application::ports::blueprint::{Application, ApplyCommand, ApplyRefusal, PlanInputs};
use crate::application::ports::department::DepartmentScope;
use crate::application::workflow::WorkflowActor;
use crate::domain::workflow::CompanyId;
use crate::entities::agent_capability::AgentId;
use crate::entities::department::DepartmentId;
use crate::entities::transport::PrincipalId;

mod agents;
mod bindings;
mod channels;
mod hold;
mod http_operations;
mod procedures;
mod record;
pub mod sandbox_setup;
mod schedules;
mod skills;
mod triggers;
mod units;

#[cfg(test)]
pub(crate) use hold::APPLY_DEADLINE;
pub(crate) use hold::{Hold, HoldLimits};
pub(crate) use record::applications;

/// The HTTP path's apply: its own transaction, committed on success and rolled back on any
/// refusal.
#[derive(Clone)]
pub struct PostgresBlueprintApply {
    persistence: super::PostgresPersistence,
    templates: ProvisioningDeployment,
}

impl PostgresBlueprintApply {
    pub fn new(persistence: super::PostgresPersistence, templates: ProvisioningDeployment) -> Self {
        Self {
            persistence,
            templates,
        }
    }
}

/// Plan 11 04D (`11A-P04-B1-F2`): every `run_as` account a blueprint apply may check against
/// `users FOR SHARE` (stated `run_as` addresses plus current binding `run_as_user_id`s in the
/// company), sorted and deduplicated so callers lock `users` before `companies`.
pub(crate) async fn run_as_accounts_on(
    db: &mut sqlx::PgConnection,
    company: CompanyId,
    blueprint: &crate::application::blueprint::document::Blueprint,
) -> AppResult<Vec<Uuid>> {
    let run_as_slugs = plan::names(blueprint).run_as;
    let mut accounts: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT revision.run_as_user_id \
           FROM workflow_bindings AS binding \
           JOIN workflow_binding_revisions AS revision \
             ON revision.company_id = binding.company_id \
            AND revision.binding_id = binding.id \
            AND revision.revision = binding.configuration_revision \
          WHERE binding.company_id = $1 \
         UNION \
         SELECT DISTINCT person.user_id \
           FROM addresses AS address \
           JOIN principals AS person \
             ON person.company_id = address.company_id AND person.id = address.principal_id \
          WHERE address.company_id = $1 \
            AND address.slug::text = ANY($2) \
            AND person.kind = 'person' \
            AND person.user_id IS NOT NULL",
    )
    .bind(company.as_uuid())
    .bind(&run_as_slugs)
    .fetch_all(db)
    .await?;
    accounts.sort_unstable();
    accounts.dedup();
    Ok(accounts)
}

#[async_trait::async_trait]
impl crate::application::ports::blueprint::BlueprintApply for PostgresBlueprintApply {
    async fn apply(&self, command: ApplyCommand) -> AppResult<Result<Application, ApplyRefusal>> {
        let scope = DepartmentScope {
            company: command.company,
            actor: command.actor,
        };
        let extra = run_as_accounts_on(
            &mut *self.persistence.pool().acquire().await?,
            command.company,
            &command.blueprint,
        )
        .await?;
        let mut tx = super::department::begin_department_write_with_accounts(
            &self.persistence,
            scope,
            &extra,
        )
        .await?;
        let hold = Hold::from(Instant::now(), self.templates.hold_limits());
        let outcome = Box::pin(apply_on(
            &mut tx,
            self.persistence.pool(),
            &self.templates,
            &command,
            hold,
        ))
        .await?;
        if outcome.is_ok() {
            tx.commit().await?;
        } else {
            tx.rollback().await?;
        }
        Ok(outcome)
    }
}

/// Apply `command` on `tx`, which the caller opened with `begin_department_write` for the
/// actor and which holds the company row for `hold`. Commits nothing: the caller commits a
/// success and rolls back a refusal, or commits its refusal receipt (p05).
///
/// Everything after the replay check runs inside one savepoint under the hold's bounds, so a
/// timeout at the hold's end is a deadline refusal that leaves the transaction usable.
pub(crate) async fn apply_on(
    tx: &mut Transaction<'_, Postgres>,
    pool: &PgPool,
    templates: &ProvisioningDeployment,
    command: &ApplyCommand,
    hold: Hold,
) -> AppResult<Result<Application, ApplyRefusal>> {
    let fingerprint = record::fingerprint(command)?;
    // Replays read under the company lock, so a concurrent apply with this key has committed.
    if let Some(replay) = record::recorded_on(tx, command.company, &command.key).await? {
        return replay.answer(&fingerprint);
    }
    let backend = hold::Backend::of(tx).await?;
    let mut savepoint = sqlx::Acquire::begin(&mut **tx).await?;
    // At the hold's end the work stops wherever it is, in a statement or in a compile (gate r7).
    let ran = tokio::time::timeout_at(
        hold.end_instant(),
        Box::pin(planned_on(
            &mut savepoint,
            templates,
            command,
            hold,
            fingerprint,
        )),
    )
    .await;
    let outcome = match ran {
        Ok(outcome) => outcome,
        Err(_) => {
            backend.stop_on(&mut savepoint, pool).await?;
            Ok(Err(ApplyRefusal::Deadline))
        }
    };
    match outcome {
        Ok(Ok(application)) => {
            savepoint.commit().await?;
            // The settings outlive the savepoint: the hold's bounds, which may be a few
            // milliseconds by now, give way to the company write's own before the caller commits;
            // later writes on this transaction get their own id.
            super::company_invite::authority::bound_statements_on(tx).await?;
            record::set_operation_on(tx, "").await?;
            Ok(Ok(application))
        }
        Ok(Err(refusal)) => {
            savepoint.rollback().await?;
            Ok(Err(refusal))
        }
        Err(error) if hold.ended_by(&error) => {
            savepoint.rollback().await?;
            Ok(Err(ApplyRefusal::Deadline))
        }
        Err(error) => {
            savepoint.rollback().await?;
            Err(error)
        }
    }
}

/// Plan again under the lock, run the steps and record the application, inside the hold.
async fn planned_on(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    command: &ApplyCommand,
    hold: Hold,
    fingerprint: String,
) -> AppResult<Result<Application, ApplyRefusal>> {
    let company = command.company;
    if !hold.bound_statements_on(tx).await? {
        return Ok(Err(ApplyRefusal::Deadline));
    }
    // Before anything about the target is read or planned (S2).
    let acting = super::administration::management_role_on(
        tx,
        command.actor.user_id(),
        company,
        ManagementTarget::Unit(command.target),
    )
    .await?
    .ok_or_else(crate::use_cases::department::department_not_found)?;
    let names = plan::names(&command.blueprint);
    // Skill writes take no company lock: hold the named rows so the read is what the steps edit.
    skills::lock_on(tx, company, &names.skills).await?;
    let scope = super::blueprint_plan::Scope {
        company: company.as_uuid(),
        target: command.target,
        actor: command.actor.user_id(),
        catalogue: templates.catalogue(),
        refused_kinds: templates.refused_kinds(),
        agent_origin: matches!(
            command.origin,
            crate::application::ports::blueprint::ApplyOrigin::Agent(_)
        ),
        setup: false,
    };
    let inputs = super::blueprint_plan::read(tx, &scope, &names).await?;
    let change = match plan::plan(
        &command.blueprint,
        &inputs,
        &command.origin.plan_origin(),
        templates.catalogue(),
    )? {
        Ok(change) => change,
        Err(refusals) => return Ok(Err(ApplyRefusal::Refused(refusals))),
    };
    if change.plan_digest != command.plan_digest {
        return Ok(Err(ApplyRefusal::Stale {
            plan_digest: change.plan_digest,
        }));
    }
    let id = Uuid::new_v4();
    let operations = record::summary(&change.steps)?;
    record::set_operation_on(tx, &id.to_string()).await?;
    let context = Context {
        templates,
        command,
        inputs: &inputs,
        application: id,
        hold,
        setup: None,
    };
    if let Err(refusal) = run_on(tx, &context, &change, &mut Bound::default()).await? {
        return Ok(Err(refusal));
    }
    if !hold.bound_statements_on(tx).await? {
        return Ok(Err(ApplyRefusal::Deadline));
    }
    let written = record::Written {
        id,
        acting: acting.to_string(),
        fingerprint,
        operations,
    };
    record::record_on(tx, command, &change, &written).await?;
    Ok(Ok(Application {
        id,
        operations: written.operations,
        replayed: false,
    }))
}

/// What every step reads besides its own payload.
struct Context<'a> {
    templates: &'a ProvisioningDeployment,
    command: &'a ApplyCommand,
    inputs: &'a PlanInputs,
    application: Uuid,
    /// How long the apply may still hold the company row.
    hold: Hold,
    setup: Option<&'a sandbox_setup::ApplySetup<'a>>,
}

impl Context<'_> {
    fn scope(&self) -> DepartmentScope {
        DepartmentScope {
            company: self.command.company,
            actor: self.command.actor,
        }
    }

    fn actor(&self) -> WorkflowActor {
        self.command.actor
    }

    fn company(&self) -> CompanyId {
        self.command.company
    }
}

/// The ids the steps' creates returned, for the later steps that name them by slug.
#[derive(Default)]
struct Bound {
    units: HashMap<String, DepartmentId>,
    agents: HashMap<String, (AgentId, PrincipalId)>,
    skills: HashMap<String, Uuid>,
    setup_skill_history: HashMap<Uuid, Vec<super::skill::SetupSkillPin>>,

    channels: HashMap<String, Uuid>,
    /// The version each carried procedure step published (B2).
    procedures: HashMap<Uuid, crate::domain::workflow::VersionId>,
    /// Binding outcomes in plan order, including omitted setup bindings.
    bindings: Vec<BoundBinding>,
    setup_losses: Vec<crate::application::ports::sandbox_setup::SetupLoss>,
    /// Unbound HTTP connection slots ensured during this apply, by slug.
    http_connections: HashMap<String, Uuid>,
}

enum BoundBinding {
    Installed(Uuid, Uuid),
    Omitted(String),
}

pub(in crate::adapters::persistence) struct SetupSkillSelections<'a> {
    scope: crate::application::agent::AgentPublicationScope,
    pins: Vec<&'a super::skill::SetupSkillPin>,
}

impl<'a> SetupSkillSelections<'a> {
    pub(in crate::adapters::persistence) fn for_agent(
        &self,
        scope: crate::application::agent::AgentPublicationScope,
    ) -> AppResult<&[&'a super::skill::SetupSkillPin]> {
        if self.scope.agent != scope.agent
            || self.scope.company != scope.company
            || self.scope.actor.user_id() != scope.actor.user_id()
        {
            return Err(unbound());
        }
        Ok(&self.pins)
    }
}

impl Bound {
    /// The version a procedure binding binds: the live one the plan named, or the one a carried
    /// procedure step of this apply published.
    fn procedure_version(
        &self,
        id: Uuid,
        version: crate::application::blueprint::operation::ProcedureVersion,
    ) -> AppResult<crate::domain::workflow::VersionId> {
        use crate::application::blueprint::operation::ProcedureVersion;
        match version {
            ProcedureVersion::Published(version) => {
                Ok(crate::domain::workflow::VersionId::new(version))
            }
            ProcedureVersion::Carried => self.procedures.get(&id).copied().ok_or_else(unbound),
        }
    }

    fn unit(&self, unit: &UnitRef) -> AppResult<DepartmentId> {
        match unit {
            UnitRef::Existing(id) => Ok(DepartmentId::new(*id)),
            UnitRef::New(slug) => self.units.get(slug.as_str()).copied().ok_or_else(unbound),
        }
    }

    fn principal(&self, principal: &PrincipalRef) -> AppResult<PrincipalId> {
        match principal {
            PrincipalRef::Existing(id) => Ok(*id),
            PrincipalRef::NewAgent(slug) => self
                .agents
                .get(slug.as_str())
                .map(|(_, principal)| *principal)
                .ok_or_else(unbound),
        }
    }

    fn skill(&self, skill: &SkillRef) -> AppResult<Uuid> {
        match skill {
            SkillRef::Existing(id) => Ok(*id),
            SkillRef::New(slug) => self.skills.get(slug.as_str()).copied().ok_or_else(unbound),
        }
    }

    fn channel(&self, channel: &ChannelRef) -> AppResult<Uuid> {
        match channel {
            ChannelRef::Existing(id) => Ok(*id),
            ChannelRef::New(slug) => self
                .channels
                .get(slug.as_str())
                .copied()
                .ok_or_else(unbound),
            // Read from the unit's provisioning record by the binding steps that name it.
            ChannelRef::OwnDesk(_) => Err(unbound()),
        }
    }
}

fn unbound() -> AppError {
    AppError::Internal("a blueprint step names an entity no earlier step created".into())
}

/// Every step in plan order, each under the hold's statement bounds and its deadline.
async fn run_on(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    change: &ChangePlan,
    bound: &mut Bound,
) -> AppResult<Result<(), ApplyRefusal>> {
    for (index, step) in change.steps.iter().enumerate() {
        // An owner may set its own bounds (`update_channel_on`); a later step never inherits them.
        if context.hold.past_deadline() || !context.hold.bound_statements_on(tx).await? {
            return Ok(Err(ApplyRefusal::Deadline));
        }
        match apply_step(tx, context, bound, &step.operation).await {
            Ok(()) => {}
            // The hold's own end: the apply as a whole ran out of time (10B-C006).
            Err(error) if context.hold.ended_by(&error) => return Ok(Err(ApplyRefusal::Deadline)),
            // A lock or statement bound an owner hit is the database's answer, not the owner's
            // refusal: it propagates as the prefix's busy answer does (gate r2.6, S1).
            Err(error) if super::company_invite::authority::is_busy(&error) => return Err(error),
            // The owner's refusal of this step (gate r2.6): reported, and nothing is kept.
            Err(
                error @ (AppError::BadRequest(_)
                | AppError::Conflict(_)
                | AppError::Forbidden(_)
                | AppError::NotFound(_)
                | AppError::CloneOnlySetup
                | AppError::ResourceOutsideUnit(_)),
            ) => {
                return Ok(Err(ApplyRefusal::Operation {
                    index,
                    op: record::op_name(&step.operation)?,
                    error,
                }));
            }
            Err(error) => return Err(error),
        }
    }
    // Finding 03 #10 (D11 r2): watchers the plan starts are checked after its last step, so the
    // document's own connections and operations count.
    if let Some((index, error)) =
        triggers::verify_started_watchers(tx, context, &change.steps).await?
    {
        return Ok(Err(ApplyRefusal::Operation {
            index,
            op: record::op_name(&change.steps[index].operation)?,
            error,
        }));
    }
    Ok(Ok(()))
}

type StepFuture<'a> = Pin<Box<dyn Future<Output = AppResult<()>> + Send + 'a>>;

/// One step through its owner (D1.4). Not `async`: every step's future is boxed, so the loop's
/// frame holds one pointer however deep an owner descends (provisioning, publication, routing).
fn apply_step<'a>(
    tx: &'a mut Transaction<'_, Postgres>,
    context: &'a Context<'_>,
    bound: &'a mut Bound,
    operation: &'a Operation,
) -> StepFuture<'a> {
    match operation {
        Operation::RestoreUnit { unit } => Box::pin(units::restore(tx, context, *unit)),
        Operation::CreateUnit(unit) => Box::pin(units::create(tx, context, bound, unit)),
        Operation::UpdateUnit { unit, changes } => {
            Box::pin(units::update(tx, context, *unit, changes))
        }
        Operation::ArchiveUnit { unit } => Box::pin(units::archive(tx, context, *unit)),
        Operation::AddMember { unit, principal } => {
            Box::pin(units::add_member(tx, context, bound, unit, principal))
        }
        Operation::RemoveMember { unit, principal } => {
            Box::pin(units::remove_member(tx, context, bound, unit, *principal))
        }
        Operation::AssignRole {
            unit,
            role,
            principal,
            decider,
            ..
        } => {
            let holder = units::Holder {
                unit,
                role: *role,
                principal,
            };
            Box::pin(units::assign_role(tx, context, bound, holder, *decider))
        }
        Operation::ClearRole {
            unit,
            role,
            principal,
        } => Box::pin(units::clear_role(
            tx, context, bound, unit, *role, *principal,
        )),
        Operation::SetBudget {
            unit, period, to, ..
        } => Box::pin(units::set_budget(tx, context, bound, unit, period, *to)),
        Operation::SetRequestRule {
            unit, asking, to, ..
        } => Box::pin(units::set_request_rule(
            tx, context, bound, unit, asking, *to,
        )),
        Operation::CreateSkill(skill) => Box::pin(skills::create(tx, context, bound, skill)),
        Operation::UpdateSkill { skill, changes } => {
            Box::pin(skills::update(tx, context, *skill, changes))
        }
        Operation::CreateAgent(agent) => Box::pin(agents::create(tx, context, bound, agent)),
        Operation::UpdateAgent { agent, changes } => {
            Box::pin(agents::update(tx, context, bound, agent.agent, changes))
        }
        Operation::SetUpOwnDesk {
            unit,
            slug,
            settings,
        } => Box::pin(channels::set_up_own_desk(
            tx,
            context,
            bound,
            unit.as_str(),
            slug.as_ref(),
            settings,
        )),
        Operation::CreateDesk {
            unit,
            slug,
            settings,
        } => Box::pin(channels::create_desk(
            tx, context, bound, unit, slug, settings,
        )),
        Operation::UpdateDesk { desk, changes }
        | Operation::UpdateRoom {
            room: desk,
            changes,
        } => Box::pin(channels::update(tx, context, *desk, changes)),
        Operation::CreateRoom {
            unit,
            slug,
            settings,
        } => Box::pin(channels::create_room(
            tx, context, bound, unit, slug, settings,
        )),
        Operation::AddRoomMember { room, principal } => Box::pin(channels::add_room_member(
            tx, context, bound, room, principal,
        )),
        Operation::RemoveRoomMember { room, principal } => {
            Box::pin(channels::remove_room_member(tx, context, *room, *principal))
        }
        Operation::CreateBinding {
            desk,
            target,
            params,
            resources,
            trigger,
            run_as,
            active,
        } => {
            let binding = bindings::NewBinding {
                desk,
                target,
                params,
                resources,
                trigger: *trigger,
                run_as: *run_as,
                active: *active,
            };
            Box::pin(bindings::create(tx, context, bound, binding))
        }
        Operation::UpdateBinding { binding, changes } => {
            Box::pin(bindings::update(tx, context, bound, *binding, changes))
        }
        Operation::SetBindingActive { binding, active } => {
            Box::pin(bindings::set_active(tx, context, *binding, *active))
        }
        Operation::CreateProcedure { unit, id, content } => {
            Box::pin(procedures::create(tx, context, bound, unit, *id, content))
        }
        Operation::UpdateProcedure {
            procedure,
            revision,
            changes,
            ..
        } => Box::pin(procedures::update(
            tx, context, bound, *procedure, *revision, changes,
        )),
        Operation::CreateSchedule { binding, schedule } => {
            Box::pin(schedules::create(tx, context, bound, *binding, schedule))
        }
        Operation::UpdateSchedule { schedule, changes } => {
            Box::pin(schedules::update(tx, context, *schedule, changes))
        }
        Operation::SetScheduleEnabled { schedule, enabled } => {
            Box::pin(schedules::set_enabled(tx, context, *schedule, *enabled))
        }
        Operation::CreateWebhookTrigger { binding, webhook } => Box::pin(triggers::create_webhook(
            tx, context, bound, *binding, webhook,
        )),
        Operation::UpdateWebhookTrigger { webhook, changes } => {
            Box::pin(triggers::update_webhook(tx, context, *webhook, changes))
        }
        Operation::CreateChangeWatcher { binding, watcher } => Box::pin(triggers::create_watcher(
            tx, context, bound, *binding, watcher,
        )),
        Operation::UpdateChangeWatcher { watcher, changes } => {
            Box::pin(triggers::update_watcher(tx, context, *watcher, changes))
        }
        Operation::SetChangeWatcherEnabled { watcher, enabled } => Box::pin(
            triggers::set_watcher_enabled(tx, context, *watcher, *enabled),
        ),
        Operation::EnsureUnboundHttpConnection { unit, slug, origin } => Box::pin(
            http_operations::ensure_unbound(tx, context, bound, unit, slug, origin),
        ),
        Operation::UpsertHttpConnectionOperation {
            unit,
            connection,
            spec,
        } => Box::pin(http_operations::upsert_operation(
            tx, context, bound, unit, connection, spec,
        )),
    }
}
