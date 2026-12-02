//! Lifecycle commands for an assistant provisioned in one transaction (p08 D2.3). They are built
//! through the checks the definition and binding services run, for a caller that already holds
//! the company lock and writes them on its own transaction.
use super::*;

/// The publication of a provisioned draft. As `DefinitionService::publish` holds it, the bundle
/// must be the draft's own workflow at `request.version`.
pub fn provisioned_publication(
    request: PublishDraft,
    draft: CompanyWorkflowDraft,
    bundle: Arc<PublishedBundle>,
) -> LifecycleResult<PreparedPublication> {
    if draft.company() != request.target.company || draft.workflow() != request.target.workflow {
        return Err(missing().into());
    }
    definitions::check_bundle(
        &bundle,
        request.target.company,
        request.target.workflow,
        request.version,
    )?;
    Ok(PreparedPublication {
        command: PublishedCommand {
            request,
            draft,
            bundle,
        },
    })
}

/// A new message-triggered binding running as its configuring actor, configured and then
/// activated: the two changes `BindingService::configure` and `activate` would prepare.
///
/// - Configure: `ConfiguredBinding::new` (company, parameters, slots) and
///   `check_message_trigger`. Readiness has nothing to resolve here, because a provisioned
///   template declares no resources; persistence re-checks the tools under its lock.
/// - Activate: the bundle checks hold by construction (the version is the one just published
///   in the same transaction), and persistence re-reads it in `verify_selection`.
pub fn provisioned_binding(
    target: BindingTarget,
    association: RelatedAssociation,
    params: serde_json::Value,
    message_trigger: crate::domain::workflow::MessageTrigger,
    bundle: Arc<PublishedBundle>,
) -> LifecycleResult<[PreparedBinding; 2]> {
    if !bundle.compiled().graph().definition().resources.is_empty() {
        return Err(AppError::BadRequest(
            "A provisioned workflow cannot declare resource slots".into(),
        )
        .into());
    }
    let configuration = Arc::new(ConfiguredBinding::new(
        BindingConfiguration {
            escalation: None,
            id: target.binding,
            revision: BindingRevision::new(1).expect("first configuration"),
            company_id: target.company,
            params,
            resources: Default::default(),
            run_as: target.actor,
            message_trigger: Some(message_trigger),
        },
        bundle,
    )?);
    configuration.check_message_trigger(association)?;
    let configured = BindingState {
        configuration,
        association,
        revision: BindingStateRevision::new(1).expect("first state"),
        active: false,
    };
    let activated = BindingState {
        revision: BindingStateRevision::new(2).expect("second state"),
        active: true,
        ..configured.clone()
    };
    Ok([
        PreparedBinding {
            actor: target.actor,
            expected: None,
            state: configured,
            room_member: None,
        },
        PreparedBinding {
            actor: target.actor,
            expected: Some(BindingStateRevision::new(1).expect("first state")),
            state: activated,
            room_member: None,
        },
    ])
}

/// A room member binding (gate 09R-P03-D1 D1.1/D1.3): `provisioned_binding` on the room for
/// `member`, admitted only when addressed (`Mentioned`) and running as the room's automation actor
/// `run_as`, which persistence checks is the room's agreed actor or the requester itself.
pub fn provisioned_room_binding(
    target: BindingTarget,
    run_as: WorkflowActor,
    room: crate::application::workflow::RelatedChannelId,
    member: crate::entities::transport::PrincipalId,
    bundle: Arc<PublishedBundle>,
) -> LifecycleResult<[PreparedBinding; 2]> {
    let [mut configured, mut activated] = provisioned_binding(
        target,
        RelatedAssociation::Channel(room),
        serde_json::json!({}),
        crate::domain::workflow::MessageTrigger::Mentioned,
        bundle,
    )?;
    for change in [&mut configured, &mut activated] {
        change.state.configuration = running_as(&change.state.configuration, run_as)?;
        change.room_member = Some(RoomMemberBinding {
            member,
            actor_chosen: false,
        });
    }
    Ok([configured, activated])
}

/// An existing room member binding re-selected for a re-added member: reconfigured onto the
/// agent's current `bundle` as `run_as`, then activated (gate 09R-P03-D1 D1.3, r2 F7).
pub fn provisioned_room_readdition(
    actor: WorkflowActor,
    run_as: WorkflowActor,
    member: crate::entities::transport::PrincipalId,
    current: &BindingState,
    bundle: Arc<PublishedBundle>,
) -> LifecycleResult<[PreparedBinding; 2]> {
    let mut reconfigured = provisioned_reconfiguration(actor, current, bundle)?;
    reconfigured.state.configuration = running_as(&reconfigured.state.configuration, run_as)?;
    let room = RoomMemberBinding {
        member,
        actor_chosen: false,
    };
    reconfigured.room_member = Some(room);
    let mut activated = provisioned_activation(actor, &reconfigured.state, true)?;
    activated.room_member = Some(room);
    Ok([reconfigured, activated])
}

/// An active room member binding moved to the room's newly chosen actor `run_as`, on its own
/// bundle, with everything else unchanged (`set_room_agent_actor`, gate 09R-P03-D1 D1.4).
pub fn provisioned_room_actor(
    actor: WorkflowActor,
    run_as: WorkflowActor,
    member: crate::entities::transport::PrincipalId,
    current: &BindingState,
) -> LifecycleResult<PreparedBinding> {
    let bundle = current.configuration.bundle().clone();
    let mut reconfigured = provisioned_reconfiguration(actor, current, bundle)?;
    reconfigured.state.configuration = running_as(&reconfigured.state.configuration, run_as)?;
    reconfigured.room_member = Some(RoomMemberBinding {
        member,
        actor_chosen: true,
    });
    Ok(reconfigured)
}

/// The same revision acting as `run_as`.
fn running_as(
    configured: &ConfiguredBinding,
    run_as: WorkflowActor,
) -> LifecycleResult<Arc<ConfiguredBinding>> {
    Ok(Arc::new(ConfiguredBinding::new(
        BindingConfiguration {
            id: configured.id(),
            revision: configured.revision(),
            company_id: configured.company_id(),
            params: configured.params().clone(),
            resources: configured.resources().clone(),
            run_as,
            message_trigger: configured.message_trigger(),
            escalation: configured.escalation(),
        },
        configured.bundle().clone(),
    )?))
}

/// `current` reconfigured onto `bundle` -- its own bundle, or a re-pointed version -- to run as
/// `actor`, with its parameters, resources, trigger and active flag unchanged: the change
/// `BindingService::configure` would prepare, for a department desk following its lead
/// (01DEP-P03-D9). The caller holds the company lock and writes it on its own transaction.
pub fn provisioned_reconfiguration(
    actor: WorkflowActor,
    current: &BindingState,
    bundle: Arc<PublishedBundle>,
) -> LifecycleResult<PreparedBinding> {
    let old = &current.configuration;
    let configuration = Arc::new(ConfiguredBinding::new(
        BindingConfiguration {
            id: old.id(),
            revision: old
                .revision()
                .get()
                .checked_add(1)
                .and_then(BindingRevision::new)
                .ok_or_else(missing)?,
            company_id: old.company_id(),
            params: old.params().clone(),
            resources: old.resources().clone(),
            run_as: actor,
            message_trigger: old.message_trigger(),
            escalation: old.escalation(),
        },
        bundle,
    )?);
    configuration.check_message_trigger(current.association)?;
    Ok(PreparedBinding {
        actor,
        expected: Some(current.revision),
        state: BindingState {
            configuration,
            association: current.association,
            revision: next_state(current.revision)?,
            active: current.active,
        },
        room_member: None,
    })
}

/// `current` activated or paused as it is configured: the change `BindingService::activate` or
/// `deactivate` would prepare.
pub fn provisioned_activation(
    actor: WorkflowActor,
    current: &BindingState,
    active: bool,
) -> LifecycleResult<PreparedBinding> {
    Ok(PreparedBinding {
        actor,
        expected: Some(current.revision),
        state: BindingState {
            revision: next_state(current.revision)?,
            active,
            ..current.clone()
        },
        room_member: None,
    })
}

fn next_state(revision: BindingStateRevision) -> LifecycleResult<BindingStateRevision> {
    Ok(revision
        .get()
        .checked_add(1)
        .and_then(BindingStateRevision::new)
        .ok_or_else(missing)?)
}

/// A configuration a blueprint states (plan 10 p04, gate `10B-P04-D1` D1.4, r2.2): the change
/// `BindingService::configure` would prepare, for a caller that holds the company lock and writes
/// it on its own transaction with `save_binding_on`.
///
/// - A new binding (`current` is `None`) is configured inactive at revision 1, with no resources
///   and the default escalation; a bundle declaring resource slots is refused, as
///   `provisioned_binding` refuses it.
/// - An existing one keeps its resources, escalation and active flag; the version, parameters,
///   trigger and run-as are the stated ones.
/// - `ConfiguredBinding::new` checks the parameters against the workflow's schema, and
///   `check_message_trigger` the trigger against the association. The run-as readiness
///   `configure` adds has nothing new to check: a new binding holds no resources, and plan refuses
///   a run-as change on one that does (r2.2). The selectable version and every check under the
///   lock are `save_binding_on`'s and `selectable_version_on`'s.
pub fn prepared_configuration(
    target: BindingTarget,
    association: RelatedAssociation,
    current: Option<&BindingState>,
    bundle: Arc<PublishedBundle>,
    change: StatedConfiguration,
) -> LifecycleResult<PreparedBinding> {
    let (revision, expected, state, active, resources, escalation) = match current {
        None => {
            if !bundle.compiled().graph().definition().resources.is_empty() {
                return Err(AppError::BadRequest(
                    "binding.resources: a blueprint cannot fill resource slots".into(),
                )
                .into());
            }
            (
                BindingRevision::new(1).expect("first configuration"),
                None,
                BindingStateRevision::new(1).expect("first state"),
                false,
                Default::default(),
                None,
            )
        }
        Some(current) => (
            current
                .configuration
                .revision()
                .get()
                .checked_add(1)
                .and_then(BindingRevision::new)
                .ok_or_else(missing)?,
            Some(current.revision),
            next_state(current.revision)?,
            current.active,
            current.configuration.resources().clone(),
            current.configuration.escalation(),
        ),
    };
    let configuration = Arc::new(ConfiguredBinding::new(
        BindingConfiguration {
            escalation,
            id: target.binding,
            revision,
            company_id: target.company,
            params: change.params,
            resources,
            run_as: change.run_as,
            message_trigger: change.message_trigger,
        },
        bundle,
    )?);
    configuration.check_message_trigger(association)?;
    Ok(PreparedBinding {
        actor: target.actor,
        expected,
        state: BindingState {
            configuration,
            association,
            revision: state,
            active,
        },
        room_member: None,
    })
}

/// What a blueprint states of a binding's configuration.
pub struct StatedConfiguration {
    pub params: serde_json::Value,
    pub run_as: WorkflowActor,
    pub message_trigger: Option<crate::domain::workflow::MessageTrigger>,
}
