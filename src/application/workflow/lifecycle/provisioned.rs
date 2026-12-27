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
    selections: PublicationSelections,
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
            selections,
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
            run_as: target.actor.into(),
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

/// A room member binding (gate 09R-P03-D1 D1.1/D1.3): configured and activated on the room for
/// `member` from its direct binding's `bundle`, `params` (e.g. `approvers` for approving agents)
/// and `resources`, admitted only when addressed (`Mentioned`) and running as the room's
/// automation actor `run_as`, which persistence checks is the room's agreed actor or the requester
/// itself.
pub fn provisioned_room_binding(
    target: BindingTarget,
    run_as: impl Into<crate::application::workflow::binding::BindingRunAs>,
    room: crate::application::workflow::RelatedChannelId,
    member: crate::entities::transport::PrincipalId,
    direct: &ConfiguredBinding,
) -> LifecycleResult<[PreparedBinding; 2]> {
    let association = RelatedAssociation::Channel(room);
    let configuration = Arc::new(ConfiguredBinding::new(
        BindingConfiguration {
            escalation: None,
            id: target.binding,
            revision: BindingRevision::new(1).expect("first configuration"),
            company_id: target.company,
            params: direct.params().clone(),
            resources: direct.resources().clone(),
            run_as: run_as.into(),
            message_trigger: Some(crate::domain::workflow::MessageTrigger::Mentioned),
        },
        direct.bundle().clone(),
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
    let room_member = Some(RoomMemberBinding {
        member,
        actor_chosen: false,
    });
    Ok([
        PreparedBinding {
            actor: target.actor,
            expected: None,
            state: configured,
            room_member,
        },
        PreparedBinding {
            actor: target.actor,
            expected: Some(BindingStateRevision::new(1).expect("first state")),
            state: activated,
            room_member,
        },
    ])
}

/// An existing room member binding re-selected for a re-added member: reconfigured onto the
/// agent's current direct binding (`bundle`, `params`, `resources`) as `run_as`, then activated
/// (gate 09R-P03-D1 D1.3, r2 F7).
pub fn provisioned_room_readdition(
    actor: WorkflowActor,
    run_as: impl Into<crate::application::workflow::binding::BindingRunAs>,
    member: crate::entities::transport::PrincipalId,
    current: &BindingState,
    direct: &ConfiguredBinding,
) -> LifecycleResult<[PreparedBinding; 2]> {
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
            params: direct.params().clone(),
            resources: direct.resources().clone(),
            run_as: run_as.into(),
            message_trigger: old.message_trigger(),
            escalation: old.escalation(),
        },
        direct.bundle().clone(),
    )?);
    configuration.check_message_trigger(current.association)?;
    let room = RoomMemberBinding {
        member,
        actor_chosen: false,
    };
    let reconfigured = PreparedBinding {
        actor,
        expected: Some(current.revision),
        state: BindingState {
            configuration,
            association: current.association,
            revision: next_state(current.revision)?,
            active: current.active,
        },
        room_member: Some(room),
    };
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

/// A room member binding brought back in line with its agent's direct binding after that binding
/// was written (fix-review D4.1): the direct binding's `bundle`, `params` and `resources` at a new
/// configuration revision, then its active flag. The room keeps its own run-as, trigger and
/// escalation. Empty when nothing differs, so a direct write that changes neither writes nothing
/// here. Prepared as the ordinary run-as rule (`actor_chosen`), which accepts the unchanged
/// run-as as long as it still manages the room's unit.
pub fn provisioned_room_follow(
    actor: WorkflowActor,
    member: crate::entities::transport::PrincipalId,
    current: &BindingState,
    direct: &BindingState,
) -> LifecycleResult<Vec<PreparedBinding>> {
    let room = Some(RoomMemberBinding {
        member,
        actor_chosen: true,
    });
    let old = &current.configuration;
    let source = &direct.configuration;
    let same_configuration = old.params() == source.params()
        && old.resources() == source.resources()
        && old.bundle().compiled().graph().definition().version_id
            == source.bundle().compiled().graph().definition().version_id;
    let mut changes = Vec::new();
    let mut state = current.clone();
    if !same_configuration {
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
                params: source.params().clone(),
                resources: source.resources().clone(),
                run_as: old.run_as(),
                message_trigger: old.message_trigger(),
                escalation: old.escalation(),
            },
            source.bundle().clone(),
        )?);
        configuration.check_message_trigger(current.association)?;
        let reconfigured = PreparedBinding {
            actor,
            expected: Some(current.revision),
            state: BindingState {
                configuration,
                revision: next_state(current.revision)?,
                ..current.clone()
            },
            room_member: room,
        };
        state = reconfigured.state.clone();
        changes.push(reconfigured);
    }
    if state.active != direct.active {
        let mut activation = provisioned_activation(actor, &state, direct.active)?;
        activation.room_member = room;
        changes.push(activation);
    }
    Ok(changes)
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
            run_as: run_as.into(),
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
            run_as: actor.into(),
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

/// A configuration a blueprint states (plan 10 p04, gate `10B-P04-D1` D1.4, r2.2;
/// `blueprint-integration-portability` p02): the change `BindingService::configure` would prepare,
/// for a caller that holds the company lock and writes it on its own transaction with
/// `save_binding_on`.
///
/// - A new binding (`current` is `None`) is configured inactive at revision 1, with the stated
///   `resources` (empty when omitted) and the default escalation.
/// - An existing one keeps its escalation and active flag; `resources` replaces the slot map when
///   stated and preserves `current.configuration.resources()` when omitted; the version,
///   parameters, trigger and run-as are the stated ones.
/// - `ConfiguredBinding::new` checks parameters and exact slot coverage against the workflow's
///   schema, and `check_message_trigger` checks the trigger against the association. Readiness,
///   unit reach, and run-as checks under the lock are `save_binding_on`'s and
///   `selectable_version_on`'s.
pub fn prepared_configuration(
    target: BindingTarget,
    association: RelatedAssociation,
    current: Option<&BindingState>,
    bundle: Arc<PublishedBundle>,
    change: StatedConfiguration,
) -> LifecycleResult<PreparedBinding> {
    configured_change(target, association, current, bundle, change, None)
}

/// The private installer supplies the checked escalation captured with the initial binding.
pub(crate) fn prepared_setup_configuration(
    target: BindingTarget,
    association: RelatedAssociation,
    bundle: Arc<PublishedBundle>,
    change: StatedConfiguration,
    escalation: Option<crate::entities::workflow_escalation::EscalationPolicy>,
) -> LifecycleResult<PreparedBinding> {
    configured_change(target, association, None, bundle, change, escalation)
}

/// A selected direct or room setup binding uses the same initial changes and retains its exact
/// roster member on both writes so the room owner can verify canonical seat and current tenure.
pub(crate) fn prepared_setup_responder(
    target: BindingTarget,
    association: RelatedAssociation,
    member: Option<crate::entities::transport::PrincipalId>,
    bundle: Arc<PublishedBundle>,
    change: StatedConfiguration,
    escalation: Option<crate::entities::workflow_escalation::EscalationPolicy>,
) -> LifecycleResult<[PreparedBinding; 2]> {
    let mut configured =
        prepared_setup_configuration(target, association, bundle, change, escalation)?;
    let mut activated = provisioned_activation(target.actor, configured.state(), true)?;
    let room_member = member.map(|member| RoomMemberBinding {
        member,
        actor_chosen: false,
    });
    configured.room_member = room_member;
    activated.room_member = room_member;
    Ok([configured, activated])
}

fn configured_change(
    target: BindingTarget,
    association: RelatedAssociation,
    current: Option<&BindingState>,
    bundle: Arc<PublishedBundle>,
    change: StatedConfiguration,
    initial_escalation: Option<crate::entities::workflow_escalation::EscalationPolicy>,
) -> LifecycleResult<PreparedBinding> {
    let (revision, expected, state, active, resources, escalation) = match current {
        None => (
            BindingRevision::new(1).expect("first configuration"),
            None,
            BindingStateRevision::new(1).expect("first state"),
            false,
            change.resources.unwrap_or_default(),
            initial_escalation,
        ),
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
            change
                .resources
                .unwrap_or_else(|| current.configuration.resources().clone()),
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
    pub resources: Option<std::collections::BTreeMap<ResourceName, RuntimeResourceId>>,
    pub run_as: crate::application::workflow::binding::BindingRunAs,
    pub message_trigger: Option<crate::domain::workflow::MessageTrigger>,
}
