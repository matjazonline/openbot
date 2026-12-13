//! A room member binding (plan 09 p03, gate 09R-P03-D1 D1.1/D1.3/D1.4): provisioned in the roster
//! transaction that adds the agent, from the agent's own autonomous workflow at the version its
//! direct binding runs, as the room's automation actor. A re-add reactivates the same binding
//! through a new revision; nothing from an earlier tenure is revived.
use super::*;
use crate::application::workflow::lifecycle::{
    provisioned_room_actor, provisioned_room_binding, provisioned_room_readdition,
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
    let direct: Option<Uuid> = sqlx::query_scalar(
        "SELECT binding.id FROM workflow_bindings AS binding \
         JOIN workflow_binding_revisions AS configuration ON configuration.company_id=binding.company_id \
           AND configuration.binding_id=binding.id AND configuration.revision=binding.configuration_revision \
         JOIN workflow_versions AS version ON version.company_id=configuration.company_id \
           AND version.id=configuration.version_id \
         JOIN workflow_definitions AS workflow ON workflow.company_id=version.company_id \
           AND workflow.id=version.workflow_id \
         WHERE binding.company_id=$1 AND binding.principal_id=$2 AND workflow.owner_agent_id=$3 \
         ORDER BY binding.id LIMIT 1",
    )
    .bind(company.as_uuid())
    .bind(member.as_uuid())
    .bind(agent)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(direct) = direct else {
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
    let run_as = super::super::bindings::room_actor_on(tx, company, association, None)
        .await?
        .unwrap_or(requester);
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
