//! A room member binding (plan 09 p03, gate 09R-P03-D1 D1.1/D1.3/D1.4): provisioned in the roster
//! transaction that adds the agent, from the agent's own autonomous workflow at the version its
//! direct binding runs, as the room's automation actor. A re-add reactivates the same binding
//! through a new revision; nothing from an earlier tenure is revived. Afterwards it follows the
//! direct binding: every write to that binding rewrites the agent's member bindings in the same
//! transaction (`follow_direct_binding_on`, fix-review D4.1), so approvers, resources and
//! activation never stay behind in a room.
use super::*;
use crate::application::workflow::lifecycle::{
    provisioned_room_actor, provisioned_room_binding, provisioned_room_follow,
    provisioned_room_readdition,
};
use crate::entities::transport::PrincipalId;

pub(crate) async fn provision_room_member_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    requester: WorkflowActor,
    room: Uuid,
    member: PrincipalId,
) -> AppResult<()> {
    let agent: Option<Uuid> = sqlx::query_scalar(
        "SELECT agent_id FROM principals WHERE company_id=$1 AND id=$2 AND kind='agent'",
    )
    .bind(company.as_uuid())
    .bind(member.as_uuid())
    .fetch_optional(&mut **tx)
    .await?;
    let Some(agent) = agent else {
        return Ok(());
    };
    // The direct binding running the agent's own workflow; an agent without one joins without a
    // member binding and its turns are refused `room.unavailable`.
    let Some(direct) = direct_binding_on(tx, company, member, agent).await? else {
        return Ok(());
    };
    let direct = binding_rows::read_binding(tx, company, WorkflowBindingId::new(direct))
        .await?
        .ok_or_else(missing)?;
    let bundle = direct.configuration.bundle();
    // A workflow whose response cannot carry the room's `mentions` cannot answer in a room: the
    // agent joins without a member binding and its turns are refused `room.unavailable`, never
    // failing the roster write for everybody (09R-P03-B1-R1-F5).
    let answers_rooms = super::super::channel_reply::room_contract()
        .validate(
            bundle
                .compiled()
                .graph()
                .definition()
                .output_schema
                .as_ref()
                .unwrap_or(&serde_json::Value::Bool(true)),
        )
        .is_ok();
    if !answers_rooms {
        return Ok(());
    }
    let channel = RelatedChannelId::new(room);
    let association = RelatedAssociation::Channel(channel);
    let run_as = if super::super::sandbox_run::is_sandbox_on(tx, company).await? {
        super::super::bindings::room_seat_on(tx, company, association, None)
            .await?
            .unwrap_or_else(|| direct.configuration.run_as())
    } else {
        super::super::bindings::room_actor_on(tx, company, association, None)
            .await?
            .unwrap_or(requester)
            .into()
    };
    let binding = WorkflowBindingId::new(ProvisioningKey::room_member(agent, room).id("binding"));
    let changes = match binding_rows::read_binding(tx, company, binding).await? {
        None => provisioned_room_binding(
            BindingTarget {
                company,
                actor: requester,
                binding,
            },
            run_as,
            channel,
            member,
            &direct.configuration,
        ),
        Some(current) => {
            provisioned_room_readdition(requester, run_as, member, &current, &direct.configuration)
        }
    }
    .map_err(lifecycle_error)?;
    for change in &changes {
        super::super::bindings::save_binding_on(tx, change).await?;
    }
    super::super::channel_reply::bootstrap_member_on(tx, company, room, member, requester, binding)
        .await
}

/// The direct binding running the agent's own workflow. Two such bindings would make the room copy
/// an arbitrary one, so the agent is refused instead (fix-review 4.1).
async fn direct_binding_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    member: PrincipalId,
    agent: Uuid,
) -> AppResult<Option<Uuid>> {
    let direct: Vec<Uuid> = sqlx::query_scalar(
        "SELECT binding.id FROM workflow_bindings AS binding \
         JOIN workflow_binding_revisions AS configuration ON configuration.company_id=binding.company_id \
           AND configuration.binding_id=binding.id AND configuration.revision=binding.configuration_revision \
         JOIN workflow_versions AS version ON version.company_id=configuration.company_id \
           AND version.id=configuration.version_id \
         JOIN workflow_definitions AS workflow ON workflow.company_id=version.company_id \
           AND workflow.id=version.workflow_id \
         WHERE binding.company_id=$1 AND binding.principal_id=$2 AND workflow.owner_agent_id=$3 \
         ORDER BY binding.id LIMIT 2",
    )
    .bind(company.as_uuid())
    .bind(member.as_uuid())
    .bind(agent)
    .fetch_all(&mut **tx)
    .await?;
    match direct.as_slice() {
        [] => Ok(None),
        [direct] => Ok(Some(*direct)),
        _ => Err(AppError::BadRequest(
            "room.ambiguous_direct_binding: this agent has two direct bindings on its own \
             workflow; remove one before it can answer in rooms"
                .into(),
        )),
    }
}

/// Rewrites the agent's room member bindings from `saved`, its direct binding, just written on
/// this transaction (fix-review D4.1). Called by `save_binding_on` for every direct-binding write,
/// so the UI, Blueprint, native provisioning and department follow all reach it. A member
/// binding is never a direct binding, so the recursion stops after one level. Only rooms the
/// agent still belongs to follow; a re-add re-reads the direct binding anyway. A member binding
/// that fails its own checks refuses the direct write, naming the room.
pub(crate) async fn follow_direct_binding_on(
    tx: &mut Transaction<'_, Postgres>,
    saved: &PreparedBinding,
) -> AppResult<()> {
    let state = saved.state();
    let Some(AddressTarget::Principal(member)) = state.association.target() else {
        return Ok(());
    };
    if saved.room_member().is_some() {
        return Ok(());
    }
    let company = state.configuration.company_id();
    let workflow = state
        .configuration
        .bundle()
        .compiled()
        .graph()
        .definition()
        .workflow_id;
    let agent: Option<Uuid> = sqlx::query_scalar(
        "SELECT agent.agent_id FROM principals AS agent \
         JOIN workflow_definitions AS workflow ON workflow.company_id=agent.company_id \
           AND workflow.owner_agent_id=agent.agent_id \
         WHERE agent.company_id=$1 AND agent.id=$2 AND agent.kind='agent' AND workflow.id=$3",
    )
    .bind(company.as_uuid())
    .bind(member.as_uuid())
    .bind(workflow.as_uuid())
    .fetch_optional(&mut **tx)
    .await?;
    let Some(agent) = agent else {
        return Ok(());
    };
    let rooms: Vec<FollowingMember> = sqlx::query_as(
        "SELECT binding.id AS binding_id, binding.channel_id AS room_id, room.name AS room_name \
           FROM workflow_bindings AS binding \
           JOIN room_members AS member ON member.company_id=binding.company_id \
            AND member.channel_id=binding.channel_id AND member.principal_id=binding.member_principal_id \
           JOIN channels AS room ON room.company_id=binding.company_id AND room.id=binding.channel_id \
          WHERE binding.company_id=$1 AND binding.member_principal_id=$2 \
          ORDER BY binding.id FOR UPDATE OF binding",
    )
    .bind(company.as_uuid())
    .bind(member.as_uuid())
    .fetch_all(&mut **tx)
    .await?;
    if rooms.is_empty() {
        return Ok(());
    }
    if direct_binding_on(tx, company, member, agent).await?
        != Some(state.configuration.id().as_uuid())
    {
        return Err(AppError::BadRequest(
            "room.ambiguous_direct_binding: this agent has two direct bindings on its own \
             workflow and answers in rooms; remove one first"
                .into(),
        ));
    }
    for room in rooms {
        let binding = WorkflowBindingId::new(room.binding_id);
        let current = binding_rows::read_binding(tx, company, binding)
            .await?
            .ok_or_else(missing)?;
        let changes = provisioned_room_follow(saved.actor(), member, &current, state)
            .map_err(lifecycle_error)?;
        if changes.is_empty() {
            continue;
        }
        let in_room = |error: AppError| match error {
            AppError::BadRequest(message) => {
                AppError::BadRequest(format!("In room {}: {message}", room.room_name))
            }
            AppError::Forbidden(message) => {
                AppError::Forbidden(format!("In room {}: {message}", room.room_name))
            }
            other => other,
        };
        for change in &changes {
            // Boxed: this is `save_binding_on` calling itself one level down.
            Box::pin(super::super::bindings::save_binding_on(tx, change))
                .await
                .map_err(in_room)?;
        }
        // The room's reply selection names an active binding's revision; a deactivated member
        // keeps its old selection, which admission refuses, until reactivation re-selects it.
        if !state.active {
            continue;
        }
        Box::pin(super::super::channel_reply::bootstrap_member_on(
            tx,
            company,
            room.room_id,
            member,
            saved.actor(),
            binding,
        ))
        .await
        .map_err(in_room)?;
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct FollowingMember {
    binding_id: Uuid,
    room_id: Uuid,
    room_name: String,
}

/// Move every active member binding of `room` to `run_as`, each with a new revision whose response
/// selection follows it, in the caller's transaction under the room's settings gate (gate
/// 09R-P03-D1 D1.4). The choice is the ordinary run-as rule: only the owner names someone else,
/// and the actor must manage the room's unit. Queued work of earlier discussions then ends
/// `room.actor_changed` at its claim.
pub(crate) async fn set_room_actor_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    requester: WorkflowActor,
    room: Uuid,
    run_as: WorkflowActor,
) -> AppResult<usize> {
    let members: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, member_principal_id FROM workflow_bindings \
         WHERE company_id=$1 AND channel_id=$2 AND member_principal_id IS NOT NULL AND active \
         ORDER BY id FOR UPDATE",
    )
    .bind(company.as_uuid())
    .bind(room)
    .fetch_all(&mut **tx)
    .await?;
    for (binding, member) in &members {
        let binding = WorkflowBindingId::new(*binding);
        let member = PrincipalId::new(*member);
        let current = binding_rows::read_binding(tx, company, binding)
            .await?
            .ok_or_else(missing)?;
        let change =
            provisioned_room_actor(requester, run_as, member, &current).map_err(lifecycle_error)?;
        super::super::bindings::save_binding_on(tx, &change).await?;
        super::super::channel_reply::bootstrap_member_on(
            tx, company, room, member, requester, binding,
        )
        .await?;
    }
    Ok(members.len())
}
