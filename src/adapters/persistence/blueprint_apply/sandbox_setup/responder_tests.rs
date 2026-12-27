//! The real agent and room owners establish source selections, which the installer rebinds.
use super::*;
use crate::{
    adapters::persistence::test_support::{insert_root_member, own_database},
    application::{
        ports::channel::{ChannelPersistence, RoomRosterChange},
        services::test_support::{SCRIPTED_MODEL, SCRIPTED_PROVIDER},
        workflow::{
            channel_reply::{
                ChannelReplies, ConfigureChannelReply, ConfigureResponder, ReplyApprovalPolicy,
            },
            sandbox_control::EvalAttemptControl,
        },
    },
    entities::{address::AddressTarget, company_member::CompanyAccessRole, transport::PrincipalId},
};

async fn manager(pool: &PgPool, company: CompanyId) -> (WorkflowActor, PrincipalId, String) {
    let user = Uuid::new_v4();
    let name = format!("selected-room-{}", user.simple());
    sqlx::query("INSERT INTO users (id,username,email,email_verified_at) VALUES($1,$2,$3,now())")
        .bind(user)
        .bind(&name)
        .bind(format!("{name}@example.test"))
        .execute(pool)
        .await
        .unwrap();
    let principal = insert_root_member(
        pool,
        company,
        user,
        CompanyAccessRole::Admin,
        AccessLevel::MAX,
    )
    .await;
    let address = sqlx::query_scalar(
        "SELECT slug::text FROM addresses WHERE company_id=$1 AND principal_id=$2 AND is_primary",
    )
    .bind(company.as_uuid())
    .bind(principal.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    (
        WorkflowActor::authenticated(user).unwrap(),
        principal,
        address,
    )
}

#[tokio::test]
async fn sandbox_clone_principals_installs_selected_direct_and_room_responders() {
    let Some(database) = own_database().await else {
        return;
    };
    let pool = &database.pool;
    let owner = Source::create(pool).await;
    let (actor, seat, member) = manager(pool, owner.company).await;
    let (_, reviewer, reviewer_member) = manager(pool, owner.company).await;
    let source = Source {
        service: owner.service.clone(),
        company: owner.company,
        root: owner.root,
        actor,
    };
    sqlx::query("INSERT INTO company_model_connections(company_id,unit_id,provider,api_key,models,default_for_unit)
        VALUES($1,$2,$3,'direct-room-source-fixture',ARRAY[$4],true)")
        .bind(source.company.as_uuid()).bind(source.root.as_uuid()).bind(SCRIPTED_PROVIDER).bind(SCRIPTED_MODEL)
        .execute(pool).await.unwrap();
    let slug: String =
        sqlx::query_scalar("SELECT slug::text FROM departments WHERE company_id=$1 AND is_root")
            .bind(source.company.as_uuid())
            .fetch_one(pool)
            .await
            .unwrap();
    let doc = format!(
        "format_version: 1\nunit:\n  slug: {slug}\n  agents:\n    - slug: selected-responder\n      name: Selected responder\n      model: {{provider: {SCRIPTED_PROVIDER}, model: {SCRIPTED_MODEL}}}\n  rooms: [{{slug: selected-room, name: Selected room, roster: [{member}, {reviewer_member}]}}]\n"
    );
    reference_cost::apply_document(&source, source.root, &doc, "direct-room-source").await;
    let principal: Uuid = sqlx::query_scalar(
        "SELECT principal_id FROM addresses WHERE company_id=$1 AND slug='selected-responder'",
    )
    .bind(source.company.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    let room: Uuid = sqlx::query_scalar(
        "SELECT channel_id FROM addresses WHERE company_id=$1 AND slug='selected-room'",
    )
    .bind(source.company.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    let p = &source.service.blueprint.persistence;
    let target = AddressTarget::Principal(PrincipalId::new(principal));
    let selected = p
        .channel_reply_settings(source.company, target, actor)
        .await
        .unwrap()
        .unwrap();
    let direct = selected.responder.unwrap();
    let binding = crate::adapters::persistence::workflow::binding_rows::read_binding(
        &mut *pool.acquire().await.unwrap(),
        source.company,
        direct.binding,
    )
    .await
    .unwrap()
    .unwrap();
    p.configure_channel_reply(ConfigureChannelReply {
        company: source.company,
        target,
        actor,
        expected: Some(selected.revision),
        responder: Some(ConfigureResponder {
            binding: direct.binding,
            expected_binding_revision: binding.revision,
            contract: direct.contract,
        }),
        approval_policy: Some(
            ReplyApprovalPolicy::new(vec![seat.as_uuid(), reviewer.as_uuid()], 180).unwrap(),
        ),
    })
    .await
    .unwrap();
    p.change_room_roster(
        actor,
        source.company.as_uuid(),
        room,
        RoomRosterChange::Add(PrincipalId::new(principal)),
    )
    .await
    .unwrap();
    let clone = owner
        .service
        .clone_setup(owner.command("selected-direct-room"))
        .await
        .unwrap();
    let digest = owner
        .service
        .freeze(FreezeSandboxSetup {
            source: owner.company,
            sandbox: clone.company,
            actor: owner.actor,
        })
        .await
        .unwrap();
    let eval = Uuid::new_v4();
    let attempt = owner
        .service
        .instantiate(InstantiateAttemptSetup {
            source: owner.company,
            actor: owner.actor,
            eval_run: eval,
            snapshot_digest: digest.clone(),
            label: "Direct and room selections".into(),
            ttl: chrono::Duration::minutes(10),
        })
        .await
        .unwrap();
    let capability = EvalAttemptControl::for_fixture(attempt.company, eval);
    assert_eq!(
        super::captured_attempt_digest(&owner, attempt.company, &capability)
            .await
            .unwrap(),
        digest
    );
    let mut previous = Vec::new();
    for tenant in [clone.company, attempt.company] {
        let facts:(Uuid,Uuid,Uuid,Uuid,Uuid,Uuid,Uuid)=sqlx::query_as(
            "SELECT direct.principal_id,room.channel_id,direct.binding_id,room.binding_id,
                    origin.run_as_standin_principal_id,member.run_as_standin_principal_id,policy.source_reviewers[2]
             FROM channel_reply_settings AS direct JOIN channel_reply_settings AS room
               ON room.company_id=direct.company_id AND room.member_principal_id=direct.principal_id
             JOIN workflow_binding_revisions AS origin ON (origin.company_id,origin.binding_id,origin.revision)=
                 (direct.company_id,direct.binding_id,direct.binding_revision)
             JOIN workflow_binding_revisions AS member ON (member.company_id,member.binding_id,member.revision)=
                 (room.company_id,room.binding_id,room.binding_revision)
             JOIN sandbox_setup_reply_policies AS policy ON (policy.company_id,policy.binding_id)=(direct.company_id,direct.binding_id)
             WHERE direct.company_id=$1 AND origin.version_id=member.version_id",
        ).bind(tenant.as_uuid()).fetch_one(pool).await.unwrap();
        let mapped:Uuid=sqlx::query_scalar("SELECT principal_id FROM sandbox_standins WHERE company_id=$1 AND source_principal_id=$2")
            .bind(tenant.as_uuid()).bind(seat.as_uuid()).fetch_one(pool).await.unwrap();
        assert_eq!((facts.4, facts.5), (mapped, mapped));
        assert_ne!(facts.0, principal);
        assert_ne!(facts.1, room);
        assert_ne!(facts.2, direct.binding.as_uuid());
        assert!(facts.6 == seat.as_uuid() || facts.6 == reviewer.as_uuid());
        previous.push((facts.0, facts.1, facts.2, facts.3, mapped));
    }
    assert_ne!(previous[0], previous[1]);
}
