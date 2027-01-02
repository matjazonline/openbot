//! Binding steps (plan 10 p04, gate `10B-P04-D1` D1.4): a responder through desk provisioning's
//! path, a template through a per-binding copy, a procedure at its published version; each then
//! configured through the lifecycle's prepared change and the binding owner.
use std::collections::BTreeMap;

use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{Bound, BoundBinding, Context, channels, unbound};
use crate::adapters::persistence::agent_publication::publish_initial_on;
use crate::adapters::persistence::blueprint_bindings::reply_mode;
use crate::adapters::persistence::company_agent::refusal_error;
use crate::adapters::persistence::workflow::provisioning::{
    DeskBinding, Responder, TemplateCopy, binding_state_on, configure_binding_on,
    provision_responder_on, publish_template_copy_on, reply_params_on, republish_responder_on,
    set_binding_active_on,
};
use crate::app_error::{AppError, AppResult};
use crate::application::agent::AgentPublicationScope;
use crate::application::blueprint::document::TriggerSpec;
use crate::application::blueprint::operation::{
    BindingChanges, BindingRef, BindingTarget, ChannelRef, PrincipalRef, ResolvedBindingResource,
};
use crate::application::ports::blueprint::LiveBindingForm;
use crate::application::workflow::lifecycle::StatedConfiguration;
use crate::application::workflow::{RelatedAssociation, RelatedChannelId, WorkflowActor};
use crate::domain::workflow::{
    CompanyId, MessageTrigger, ResourceName, RuntimeResourceId, VersionId, WorkflowBindingId,
};
use crate::entities::agent_capability::AgentId;
use crate::entities::department::DepartmentId;
use crate::entities::transport::PrincipalId;

/// A `CreateBinding` step's payload.
pub(super) struct NewBinding<'a> {
    pub desk: &'a ChannelRef,
    pub target: &'a BindingTarget,
    pub params: &'a serde_json::Value,
    pub resources: &'a BTreeMap<ResourceName, ResolvedBindingResource>,
    pub trigger: Option<TriggerSpec>,
    pub run_as: Option<PrincipalId>,
    pub active: bool,
}

pub(super) fn resolve_dependent_binding(
    context: &Context<'_>,
    bound: &mut Bound,
    binding: BindingRef,
    omitted_reason: &str,
) -> AppResult<Option<(Uuid, Uuid)>> {
    match binding {
        BindingRef::Existing(id) => {
            let live = context
                .inputs
                .bindings
                .iter()
                .find(|candidate| candidate.id == id)
                .ok_or_else(unbound)?;
            Ok(Some((id, live.desk)))
        }
        BindingRef::New(index) => match bound.bindings.get(index as usize).ok_or_else(unbound)? {
            BoundBinding::Installed(binding, desk) => Ok(Some((*binding, *desk))),
            BoundBinding::Omitted(desk) => {
                bound
                    .setup_losses
                    .push(super::sandbox_setup::document::loss(
                        desk,
                        omitted_reason,
                        true,
                        1,
                    ));
                Ok(None)
            }
        },
    }
}

pub(super) async fn create(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &mut Bound,
    binding: NewBinding<'_>,
) -> AppResult<()> {
    if let Some(setup) = context.setup {
        return Box::pin(create_setup_on(tx, context, setup, bound, binding)).await;
    }
    let desk = desk_on(tx, context, bound, binding.desk).await?;
    let run_as = run_as_on(tx, context, binding.run_as).await?;
    let message_trigger = binding.trigger.map(MessageTrigger::from);
    let mut params = binding.params.clone();
    let (id, version) = match binding.target {
        BindingTarget::Responder {
            agent,
            reply,
            steps,
        } => {
            // Provisioned as desk provisioning leaves it: its reply mode's parameters, the
            // `direct` trigger the plan states, run as the actor.
            let id = responder_on(tx, context, bound, desk, agent, *reply, steps).await?;
            bound
                .bindings
                .push(BoundBinding::Installed(id.as_uuid(), desk));
            if binding.run_as.is_none() && binding.resources.is_empty() {
                return set_binding_active_on(
                    tx,
                    context.company(),
                    context.actor(),
                    id,
                    binding.active,
                )
                .await;
            }
            // A stated run-as restates the provisioned configuration.
            let state = binding_state_on(tx, context.company(), id).await?;
            params = state.configuration.params().clone();
            (id, bound_version(&state))
        }
        BindingTarget::Template { name, revision } => {
            let copy = TemplateCopy {
                company: context.company(),
                actor: context.actor(),
                template: name,
                revision: *revision,
                managing: desk_unit_on(tx, context.company(), desk).await?,
            };
            let version = Box::pin(publish_template_copy_on(tx, context.templates, copy))
                .await?
                .map_err(refusal_error)?;
            (WorkflowBindingId::new(Uuid::new_v4()), version)
        }
        BindingTarget::Procedure { id, version } => (
            WorkflowBindingId::new(Uuid::new_v4()),
            bound.procedure_version(*id, *version)?,
        ),
    };
    if !matches!(binding.target, BindingTarget::Responder { .. }) {
        bound
            .bindings
            .push(BoundBinding::Installed(id.as_uuid(), desk));
    }
    configure_binding_on(
        tx,
        DeskBinding {
            company: context.company(),
            actor: context.actor(),
            desk,
            binding: id,
            version,
            stated: StatedConfiguration {
                params,
                resources: Some(resource_ids(binding.resources)),
                run_as: run_as.into(),
                message_trigger,
            },
        },
    )
    .await?;
    set_binding_active_on(tx, context.company(), context.actor(), id, binding.active).await
}

async fn create_setup_on(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    setup: &super::sandbox_setup::ApplySetup<'_>,
    bound: &mut Bound,
    planned: NewBinding<'_>,
) -> AppResult<()> {
    use crate::adapters::persistence::workflow::provisioning::{
        configure_setup_binding_on, provision_setup_responder_on, publish_setup_template_on,
    };
    let desk = desk_on(tx, context, bound, planned.desk).await?;
    let principal = planned.run_as.ok_or_else(|| {
        AppError::BadRequest("A sandbox binding requires its mapped run-as seat".into())
    })?;
    let id = WorkflowBindingId::new(Uuid::new_v4());
    let mut binding = DeskBinding {
        company: context.company(),
        actor: context.actor(),
        desk,
        binding: id,
        version: VersionId::new(Uuid::nil()),
        stated: StatedConfiguration {
            params: planned.params.clone(),
            resources: Some(resource_ids(planned.resources)),
            run_as: crate::application::workflow::binding::BindingRunAs::StandIn(principal),
            message_trigger: planned.trigger.map(MessageTrigger::from),
        },
    };
    let desk_slug: String = sqlx::query_scalar(
        "SELECT slug::text FROM addresses WHERE company_id=$1 AND channel_id=$2 AND is_primary",
    )
    .bind(context.company().as_uuid())
    .bind(desk)
    .fetch_one(&mut **tx)
    .await?;
    if !super::sandbox_setup::eligible_seat_on(
        tx,
        context.company(),
        principal,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
    )
    .await?
    {
        bound
            .setup_losses
            .push(super::sandbox_setup::document::loss(
                &desk_slug,
                super::sandbox_setup::document::UNAVAILABLE_BINDING_SEAT,
                true,
                1,
            ));
        bound.bindings.push(BoundBinding::Omitted(desk_slug));
        return Ok(());
    }
    let detail;
    let escalation;
    match planned.target {
        BindingTarget::Responder {
            agent,
            reply,
            steps,
        } => {
            let (agent_id, slug) = match agent {
                PrincipalRef::NewAgent(slug) => {
                    let (id, _) = bound.agents.get(slug.as_str()).ok_or_else(unbound)?;
                    (*id, slug.to_string())
                }
                PrincipalRef::Existing(principal) => {
                    existing_agent_on(tx, context.company(), *principal).await?
                }
            };
            detail = setup.bindings.get(&(desk_slug, 0, slug.clone()));
            escalation = detail.and_then(|detail| detail.escalation);
            if let Some(detail) = detail {
                binding.stated.message_trigger = detail.trigger.map(MessageTrigger::from);
            }
            if matches!(
                reply,
                crate::application::blueprint::document::ReplySpec::Reviewed
            ) {
                let reviewer = detail
                    .and_then(|detail| detail.responder_reviewer)
                    .and_then(|original| setup.people.get(&original));
                let reviewer = reviewer.ok_or_else(|| {
                    AppError::BadRequest(
                        "The setup is missing the responder's mapped reviewer".into(),
                    )
                })?;
                binding.stated.params =
                    serde_json::json!({"reviewer": reviewer.as_uuid().to_string()});
            }
            let responder = Responder {
                company: context.company(),
                actor: context.actor(),
                agent: agent_id.as_uuid(),
                agent_slug: &slug,
                reply_mode: reply_mode(*reply),
                steps,
            };
            provision_setup_responder_on(
                tx,
                context.templates,
                setup.authority,
                responder,
                binding,
                planned.active,
                escalation,
            )
            .await?;
        }
        BindingTarget::Template { name, revision } => {
            let copy = TemplateCopy {
                company: context.company(),
                actor: context.actor(),
                template: name,
                revision: *revision,
                managing: desk_unit_on(tx, context.company(), desk).await?,
            };
            binding.version =
                publish_setup_template_on(tx, context.templates, copy, setup.authority)
                    .await?
                    .map_err(refusal_error)?;
            detail = setup.bindings.get(&(desk_slug, 1, name.clone()));
            escalation = detail.and_then(|detail| detail.escalation);
            if let Some(detail) = detail {
                binding.stated.message_trigger = detail.trigger.map(MessageTrigger::from);
            }
            super::sandbox_setup::responders::rebase_binding_reviewers_on(
                tx,
                context.company(),
                binding.version,
                &mut binding.stated.params,
                |id| {
                    setup
                        .people
                        .get(&PrincipalId::new(id))
                        .map(|principal| principal.as_uuid())
                        .ok_or_else(|| {
                            AppError::BadRequest(
                                "The binding reviewer has no eligible local stand-in.".into(),
                            )
                        })
                },
            )
            .await?;
            configure_setup_binding_on(tx, setup.authority, binding, planned.active, escalation)
                .await?;
        }
        BindingTarget::Procedure { id, version } => {
            binding.version = bound.procedure_version(*id, *version)?;
            detail = setup.bindings.get(&(desk_slug, 2, id.to_string()));
            escalation = detail.and_then(|detail| detail.escalation);
            if let Some(detail) = detail {
                binding.stated.message_trigger = detail.trigger.map(MessageTrigger::from);
            }
            super::sandbox_setup::responders::rebase_binding_reviewers_on(
                tx,
                context.company(),
                binding.version,
                &mut binding.stated.params,
                |id| {
                    setup
                        .people
                        .get(&PrincipalId::new(id))
                        .map(|principal| principal.as_uuid())
                        .ok_or_else(|| {
                            AppError::BadRequest(
                                "The binding reviewer has no eligible local stand-in.".into(),
                            )
                        })
                },
            )
            .await?;
            configure_setup_binding_on(tx, setup.authority, binding, planned.active, escalation)
                .await?;
        }
    }
    if let Some(selected) = detail.and_then(|detail| detail.selected.as_ref()) {
        select_setup_response(
            tx,
            setup,
            SetupResponseTarget {
                company: context.company(),
                actor: context.actor(),
                address: crate::entities::address::AddressTarget::Desk(desk),
                member: None,
            },
            id,
            selected,
        )
        .await?;
    }
    if escalation.is_some() {
        super::sandbox_setup::assets::protect(tx, context.company(), "escalation", id.as_uuid())
            .await?;
    }
    bound
        .bindings
        .push(BoundBinding::Installed(id.as_uuid(), desk));
    Ok(())
}

pub(super) struct SetupResponseTarget {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub address: crate::entities::address::AddressTarget,
    pub member: Option<PrincipalId>,
}

pub(super) async fn select_setup_response(
    tx: &mut Transaction<'_, Postgres>,
    setup: &super::sandbox_setup::ApplySetup<'_>,
    target: SetupResponseTarget,
    id: WorkflowBindingId,
    selected: &super::sandbox_setup::binding_setup::Selection,
) -> AppResult<()> {
    use crate::application::workflow::channel_reply::{
        ConfigureChannelReply, ConfigureResponder, ReplyApprovalPolicy,
    };
    let binding = binding_state_on(tx, target.company, id).await?;
    let approvers = selected.policy.as_ref().map(ReplyApprovalPolicy::reviewers);
    let policy = selected
        .policy
        .as_ref()
        .map(|policy| {
            let reviewers = policy
                .reviewers()
                .iter()
                .map(|original| {
                    setup
                        .people
                        .get(&PrincipalId::new(*original))
                        .map(|local| local.as_uuid())
                        .ok_or_else(|| {
                            AppError::BadRequest(
                                "A required final reply reviewer has no eligible local seat".into(),
                            )
                        })
                })
                .collect::<AppResult<_>>()?;
            ReplyApprovalPolicy::new(reviewers, policy.timeout().seconds())
        })
        .transpose()?;
    let request = ConfigureChannelReply {
        company: target.company,
        target: target.address,
        actor: target.actor,
        expected: None,
        responder: Some(ConfigureResponder {
            binding: id,
            expected_binding_revision: binding.revision,
            contract: selected.contract.clone(),
        }),
        approval_policy: policy,
    };
    use crate::adapters::persistence::workflow::{
        save_setup_response_on, save_setup_response_with_policy_on,
    };
    if let Some(approvers) = approvers {
        save_setup_response_with_policy_on(tx, &request, target.member, setup.authority, approvers)
            .await
    } else {
        save_setup_response_on(tx, &request, target.member, setup.authority).await
    }
}

/// A live binding's changed settings over its configuration; a responder change first publishes
/// the recomposed workflow it then binds.
pub(super) async fn update(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    binding: Uuid,
    changes: &BindingChanges,
) -> AppResult<()> {
    let live = context
        .inputs
        .bindings
        .iter()
        .find(|candidate| candidate.id == binding)
        .ok_or_else(unbound)?;
    let id = WorkflowBindingId::new(binding);
    let state = binding_state_on(tx, context.company(), id).await?;
    let mut version = bound_version(&state);
    let mut responder_params = None;
    if let Some(change) = &changes.responder {
        let LiveBindingForm::Responder { agent, .. } = &live.form else {
            return Err(unbound());
        };
        let (agent, slug) = existing_agent_on(tx, context.company(), *agent).await?;
        let responder = Responder {
            company: context.company(),
            actor: context.actor(),
            agent: agent.as_uuid(),
            agent_slug: &slug,
            reply_mode: reply_mode(change.to.reply),
            steps: &change.to.steps,
        };
        version = Box::pin(republish_responder_on(tx, context.templates, responder, id))
            .await?
            .map_err(refusal_error)?;
        if change.from.reply != change.to.reply {
            // The new reply mode's parameters, derived as desk provisioning derives them (F3).
            let mode = reply_mode(change.to.reply);
            responder_params =
                Some(reply_params_on(tx, context.company(), context.actor(), mode).await?);
        }
    }
    if let Some(change) = &changes.version {
        version = bound.procedure_version(live.definition, change.to)?;
    }
    let run_as = match &changes.run_as {
        Some(change) => run_as_on(tx, context, Some(change.to)).await?.into(),
        None => state.configuration.run_as(),
    };
    let stated = StatedConfiguration {
        params: match (&changes.params, responder_params) {
            (Some(change), _) => change.to.clone(),
            (None, Some(params)) => params,
            (None, None) => state.configuration.params().clone(),
        },
        resources: changes
            .resources
            .as_ref()
            .map(|change| resource_ids(&change.to)),
        run_as,
        message_trigger: changes.trigger.as_ref().map_or_else(
            || state.configuration.message_trigger(),
            |change| change.to.map(MessageTrigger::from),
        ),
    };
    configure_binding_on(
        tx,
        DeskBinding {
            company: context.company(),
            actor: context.actor(),
            desk: live.desk,
            binding: id,
            version,
            stated,
        },
    )
    .await
}

pub(super) async fn set_active(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    binding: Uuid,
    active: bool,
) -> AppResult<()> {
    set_binding_active_on(
        tx,
        context.company(),
        context.actor(),
        WorkflowBindingId::new(binding),
        active,
    )
    .await
}

/// The responder's workflow and binding, provisioned on `desk` for the agent, published first if
/// it never was (as a department desk's new lead is).
async fn responder_on(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    desk: Uuid,
    agent: &PrincipalRef,
    reply: crate::application::blueprint::document::ReplySpec,
    steps: &[crate::application::workflow::templates::CustomStep],
) -> AppResult<WorkflowBindingId> {
    let (agent_id, slug) = match agent {
        PrincipalRef::NewAgent(slug) => {
            let (agent, _) = bound.agents.get(slug.as_str()).ok_or_else(unbound)?;
            (*agent, slug.to_string())
        }
        PrincipalRef::Existing(principal) => {
            existing_agent_on(tx, context.company(), *principal).await?
        }
    };
    publish_initial_on(
        tx,
        AgentPublicationScope {
            company: context.company(),
            actor: context.actor(),
            agent: agent_id,
        },
    )
    .await?;
    let principal = bound.principal(agent)?;
    // One record per responder an application makes: a document names an agent once per desk.
    let command_key = format!(
        "blueprint:{}:{}:{}",
        context.application,
        desk,
        principal.as_uuid()
    );
    let responder = Responder {
        company: context.company(),
        actor: context.actor(),
        agent: agent_id.as_uuid(),
        agent_slug: &slug,
        reply_mode: reply_mode(reply),
        steps,
    };
    // Boxed: provisioning compiles and publishes the reply workflow.
    Box::pin(provision_responder_on(
        tx,
        context.templates,
        responder,
        desk,
        &command_key,
    ))
    .await?
    .map_err(refusal_error)
}

/// The desk a binding step names; a created unit's own desk is read from its provisioning record.
async fn desk_on(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    desk: &ChannelRef,
) -> AppResult<Uuid> {
    match desk {
        ChannelRef::OwnDesk(unit) => {
            let unit = bound
                .units
                .get(unit.as_str())
                .copied()
                .ok_or_else(unbound)?;
            channels::own_desk_on(tx, context.company(), unit).await
        }
        other => bound.channel(other),
    }
}

/// The unit that manages the desk, which manages a template copy made for it (r2.1).
async fn desk_unit_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    desk: Uuid,
) -> AppResult<DepartmentId> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT department_id FROM channels WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(desk)
    .fetch_optional(&mut **tx)
    .await?
    .map(DepartmentId::new)
    .ok_or_else(crate::use_cases::channel::channel_not_found)
}

/// The agent behind a company agent principal, and its slug.
async fn existing_agent_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    principal: PrincipalId,
) -> AppResult<(AgentId, String)> {
    sqlx::query_as::<_, (Uuid, String)>(
        "SELECT agent.id, agent.slug FROM principals AS principal \
         JOIN agents AS agent \
           ON agent.company_id = principal.company_id AND agent.id = principal.agent_id \
         WHERE principal.company_id = $1 AND principal.id = $2 AND principal.kind = 'agent'",
    )
    .bind(company.as_uuid())
    .bind(principal.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    .map(|(agent, slug)| (AgentId::new(agent), slug))
    .ok_or_else(|| AppError::Conflict("a responder's agent changed; plan again".into()))
}

/// The person a binding runs as: the stated one, else the applying person.
async fn run_as_on(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    run_as: Option<PrincipalId>,
) -> AppResult<WorkflowActor> {
    let Some(principal) = run_as else {
        return Ok(context.actor());
    };
    let user: Uuid = sqlx::query_scalar(
        "SELECT user_id FROM principals \
         WHERE company_id = $1 AND id = $2 AND kind = 'person' AND user_id IS NOT NULL",
    )
    .bind(context.company().as_uuid())
    .bind(principal.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| AppError::Conflict("a binding's run-as changed; plan again".into()))?;
    WorkflowActor::authenticated(user)
}

fn resource_ids(
    resources: &BTreeMap<ResourceName, ResolvedBindingResource>,
) -> BTreeMap<ResourceName, RuntimeResourceId> {
    resources
        .iter()
        .map(|(slot, resource)| (slot.clone(), resource.id()))
        .collect()
}

fn bound_version(state: &crate::application::workflow::lifecycle::BindingState) -> VersionId {
    state
        .configuration
        .bundle()
        .compiled()
        .graph()
        .definition()
        .version_id
}
