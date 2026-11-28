//! Rooms against PostgreSQL (plan 09 p01): the schema's guards (`room_schema_`), roster-derived
//! grants (`room_grants_`), the read and participation rule (`room_authorization_`), management
//! and its audit (`room_management_`), and retirement (`room_retirement_`).
use super::*;
use crate::application::ports::channel::{
    ChannelPersistence, ChannelUpdate, ChannelWrite, RoomCreate, RoomRosterChange,
};
use crate::entities::access_level::AccessLevel;
use crate::entities::channel::{Channel, ChannelKind, MAX_ROOM_MEMBERS};
use crate::entities::company_member::CompanyMembership;
use crate::entities::participant::{PrincipalAccessContext, PrincipalGrantAuthority};
use crate::use_cases::agent::SpamScanning;
use crate::use_cases::channel::ChannelUseCases;

#[path = "room_addressing_tests.rs"]
mod addressing;
#[path = "room_competing_tests.rs"]
mod competing;
#[path = "room_turn_tests.rs"]
mod turns;

pub(super) fn channels(f: &Departments) -> ChannelUseCases {
    ChannelUseCases::new(
        Arc::new(f.persistence.clone()),
        Arc::new(f.persistence.clone()),
        Arc::new(f.persistence.clone()),
        SpamScanning::Available,
    )
}

pub(super) fn settings(slug: &str, unit: DepartmentId) -> ChannelWrite {
    ChannelWrite {
        name: format!("Room {slug}"),
        slug: slug.into(),
        enabled: true,
        department_id: Some(unit),
        ..ChannelWrite::default()
    }
}

/// A room in `unit` created by the owner through the use case.
pub(super) async fn room(
    f: &Departments,
    slug: &str,
    unit: DepartmentId,
    members: &[PrincipalId],
) -> Channel {
    channels(f)
        .create_room(
            f.owner,
            f.company,
            RoomCreate {
                settings: settings(slug, unit),
                members: members.to_vec(),
            },
        )
        .await
        .expect("the owner creates a room")
}

/// A desk in `unit` created by the owner.
async fn desk(f: &Departments, slug: &str, unit: DepartmentId) -> Channel {
    channels(f)
        .create_channel(
            f.owner,
            f.company,
            ChannelWrite {
                name: slug.into(),
                slug: slug.into(),
                enabled: true,
                department_id: Some(unit),
                ..ChannelWrite::default()
            },
            false,
        )
        .await
        .expect("the owner creates a desk")
}

pub(super) async fn reload(f: &Departments, channel: Uuid) -> Channel {
    ChannelPersistence::get_by_id(&f.persistence, channel)
        .await
        .unwrap()
        .expect("the channel exists")
}

/// Every grant on the channel as `(principal, capability, provenance)`, sorted.
pub(super) async fn grants(f: &Departments, channel: Uuid) -> Vec<(Uuid, String, String)> {
    sqlx::query_as(
        "SELECT principal_id, capability, provenance FROM channel_principal_grants \
          WHERE company_id = $1 AND channel_id = $2 ORDER BY principal_id, capability, provenance",
    )
    .bind(f.company)
    .bind(channel)
    .fetch_all(f.pool())
    .await
    .unwrap()
}

/// The exact grants a roster of `members` must produce.
pub(super) fn roster_grants(members: &[PrincipalId]) -> Vec<(Uuid, String, String)> {
    let mut expected: Vec<_> = members
        .iter()
        .flat_map(|member| {
            ["participate", "view"].map(|capability| {
                (
                    member.as_uuid(),
                    capability.into(),
                    "room_membership".into(),
                )
            })
        })
        .collect();
    expected.sort();
    expected
}

pub(super) async fn roster(f: &Departments, room: Uuid) -> Vec<Uuid> {
    sqlx::query_scalar(
        "SELECT principal_id FROM room_members WHERE company_id = $1 AND channel_id = $2 \
          ORDER BY principal_id",
    )
    .bind(f.company)
    .bind(room)
    .fetch_all(f.pool())
    .await
    .unwrap()
}

pub(super) async fn revision(f: &Departments, channel: Uuid) -> i64 {
    sqlx::query_scalar("SELECT settings_revision FROM channels WHERE id = $1")
        .bind(channel)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

pub(super) async fn viewer(f: &Departments, user: Uuid) -> crate::entities::user::Viewer {
    let (email, verified): (String, Option<chrono::DateTime<chrono::Utc>>) =
        sqlx::query_as("SELECT email, email_verified_at FROM users WHERE id = $1")
            .bind(user)
            .fetch_one(f.pool())
            .await
            .unwrap();
    crate::entities::user::Viewer {
        user_id: user,
        email: email.into(),
        email_verified_at: verified,
    }
}

fn context(principal: PrincipalId, membership: CompanyMembership) -> PrincipalAccessContext {
    PrincipalAccessContext {
        principal_id: Some(principal),
        membership,
        access_level: AccessLevel::PUBLIC,
        grant_authority: PrincipalGrantAuthority::Available,
    }
}

/// A raw room row, bypassing the application, as a writer that skips it would.
async fn raw_channel(
    f: &Departments,
    kind: &str,
    access_mode: &str,
    add_3rd_party: bool,
) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO channels (id, company_id, name, access_mode, add_3rd_party, created_by, \
             department_id, kind) \
         VALUES ($1, $2, 'Raw', $3, $4, $5, (SELECT id FROM departments WHERE company_id=$2 AND is_root), $6)",
    )
    .bind(id)
    .bind(f.company)
    .bind(access_mode)
    .bind(add_3rd_party)
    .bind(json!({"actor_type": "system", "actor_id": null, "actor_name": "Test"}))
    .bind(kind)
    .execute(f.pool())
    .await
    .map(|_| id)
}

pub(super) async fn raw_member(
    f: &Departments,
    room: Uuid,
    principal: PrincipalId,
) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    sqlx::query(
        "INSERT INTO room_members (company_id, channel_id, principal_id, created_by) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(f.company)
    .bind(room)
    .bind(principal.as_uuid())
    .bind(json!({"actor_type": "system", "actor_id": null, "actor_name": "Test"}))
    .execute(f.pool())
    .await
}

async fn raw_grant(
    f: &Departments,
    channel: Uuid,
    principal: PrincipalId,
    provenance: &str,
) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
    sqlx::query(
        "INSERT INTO channel_principal_grants \
             (company_id, channel_id, principal_id, capability, provenance) \
         VALUES ($1, $2, $3, 'view', $4)",
    )
    .bind(f.company)
    .bind(channel)
    .bind(principal.as_uuid())
    .bind(provenance)
    .execute(f.pool())
    .await
}

/// Post into a room through the real canonical ingest (the product compose path), as `user`.
pub(super) async fn post_as(
    f: &Departments,
    room: Uuid,
    user: Uuid,
    thread: Option<Uuid>,
) -> crate::use_cases::thread::InboundIngestResult {
    try_post_as(f, room, user, thread)
        .await
        .expect("the ingest itself succeeds")
}

pub(super) async fn try_post_as(
    f: &Departments,
    room: Uuid,
    user: Uuid,
    thread: Option<Uuid>,
) -> AppResult<crate::use_cases::thread::InboundIngestResult> {
    let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
        .bind(user)
        .fetch_one(f.pool())
        .await
        .unwrap();
    post_from(f, room, email, thread).await
}

/// Post as whoever the email identity resolves to.
pub(super) async fn post_from(
    f: &Departments,
    room: Uuid,
    email: String,
    thread: Option<Uuid>,
) -> AppResult<crate::use_cases::thread::InboundIngestResult> {
    use crate::entities::address::AddressTarget;
    use crate::use_cases::thread::{CanonicalMessageIngress, IngressOrigin};
    let mut ingress = CanonicalMessageIngress::new(
        f.company,
        AddressTarget::Desk(room),
        crate::application::ports::thread::qualified_email_identity(email).unwrap(),
        "Room message",
        IngressOrigin::TrustedApplication,
    )
    .with_subject("Room subject");
    if let Some(thread) = thread {
        ingress = ingress.with_target_thread(thread);
    }
    crate::adapters::persistence::test_support::thread_use_cases(&f.persistence, "example.test")
        .ingest_canonical(ingress)
        .await
}

// ---- room_schema_ ---------------------------------------------------------------------------

#[tokio::test]
async fn room_schema_kind_is_fixed_and_rooms_admit_members_only() {
    let Some(f) = Departments::new().await else {
        return;
    };
    assert_eq!(
        refused_by(raw_channel(&f, "room", "public", false).await),
        "channels_room_access"
    );
    assert_eq!(
        refused_by(raw_channel(&f, "room", "members", true).await),
        "channels_room_access"
    );
    assert_eq!(
        refused_by(raw_channel(&f, "lounge", "members", false).await),
        "channels_kind_check"
    );
    let unit = f.create("Product", None).await;
    let other = f.create("Sales", None).await;
    let product_room = room(&f, "launch", unit.id, &[]).await;
    assert_eq!(product_room.kind, ChannelKind::Room);
    assert_eq!(
        reload(&f, product_room.id).await.access_mode,
        crate::entities::channel::ChannelAccessMode::Members
    );
    let flip = sqlx::query("UPDATE channels SET kind = 'desk' WHERE id = $1")
        .bind(product_room.id)
        .execute(f.pool())
        .await;
    assert_eq!(refused_by(flip), "channels_kind_fixed");
    let moved = sqlx::query("UPDATE channels SET department_id = $2 WHERE id = $1")
        .bind(product_room.id)
        .bind(other.id.as_uuid())
        .execute(f.pool())
        .await;
    assert_eq!(refused_by(moved), "channels_room_owner_fixed");
    let product_desk = desk(&f, "product-desk", unit.id).await;
    assert_eq!(product_desk.kind, ChannelKind::Desk);
    let to_room = sqlx::query("UPDATE channels SET kind = 'room' WHERE id = $1")
        .bind(product_desk.id)
        .execute(f.pool())
        .await;
    assert_eq!(refused_by(to_room), "channels_kind_fixed");
    // A desk may still move between units.
    sqlx::query("UPDATE channels SET department_id = $2 WHERE id = $1")
        .bind(product_desk.id)
        .bind(other.id.as_uuid())
        .execute(f.pool())
        .await
        .expect("a desk moves");
}

#[tokio::test]
async fn room_schema_member_guards_refuse_desks_outsiders_and_rewrites() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let root = f.root_id().await;
    let lounge = room(&f, "lounge", root, &[]).await;
    let plain = desk(&f, "plain", root).await;
    assert_eq!(
        refused_by(raw_member(&f, plain.id, f.member_principal).await),
        "room_members_room"
    );
    for outsider in [f.external_principal, f.system_principal] {
        assert_eq!(
            refused_by(raw_member(&f, lounge.id, outsider).await),
            "room_members_principal"
        );
    }
    // Another company's person is no principal of this company at all.
    assert_eq!(
        refused_by(raw_member(&f, lounge.id, f.foreign_principal).await),
        "room_members_principal"
    );
    // A supplied kind or incarnation must be the actual one.
    let forged = sqlx::query(
        "INSERT INTO room_members (company_id, channel_id, principal_id, member_kind, created_by) \
         VALUES ($1, $2, $3, 'agent', $4)",
    )
    .bind(f.company)
    .bind(lounge.id)
    .bind(f.member_principal.as_uuid())
    .bind(json!({"actor_type": "system", "actor_id": null, "actor_name": "Test"}))
    .execute(f.pool())
    .await;
    assert_eq!(refused_by(forged), "room_members_principal");

    raw_member(&f, lounge.id, f.member_principal).await.unwrap();
    raw_member(&f, lounge.id, f.agent_principal).await.unwrap();
    let rows: Vec<(Uuid, String, Option<Uuid>)> = sqlx::query_as(
        "SELECT principal_id, member_kind, root_membership_id FROM room_members \
          WHERE channel_id = $1 ORDER BY member_kind",
    )
    .bind(lounge.id)
    .fetch_all(f.pool())
    .await
    .unwrap();
    let incarnation: Uuid = sqlx::query_scalar(
        "SELECT id FROM department_members WHERE company_id = $1 AND principal_id = $2 \
           AND root_user_id IS NOT NULL",
    )
    .bind(f.company)
    .bind(f.member_principal.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(
        rows,
        vec![
            (f.agent_principal.as_uuid(), "agent".into(), None),
            (
                f.member_principal.as_uuid(),
                "person".into(),
                Some(incarnation)
            ),
        ]
    );
    let rewrite = sqlx::query("UPDATE room_members SET created_at = now() WHERE channel_id = $1")
        .bind(lounge.id)
        .execute(f.pool())
        .await;
    assert_eq!(refused_by(rewrite), "room_members_immutable");
}

/// The root membership incarnation is structural: when it goes (here through a bare retirement
/// statement), the room row and its grants go, and without one a person cannot be added.
#[tokio::test]
async fn room_schema_member_pins_the_root_membership_incarnation() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let lounge = room(&f, "pinned", f.root_id().await, &[f.member_principal]).await;
    assert_eq!(
        grants(&f, lounge.id).await,
        roster_grants(&[f.member_principal])
    );
    let before = revision(&f, lounge.id).await;
    // The retirement statement itself, without the application around it: its trigger removes
    // the root membership, and the room row and grants go with it.
    sqlx::query("UPDATE principals SET kind = 'external', user_id = NULL WHERE id = $1")
        .bind(f.member_principal.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    assert!(roster(&f, lounge.id).await.is_empty());
    assert!(grants(&f, lounge.id).await.is_empty());
    assert!(revision(&f, lounge.id).await > before);
    assert_eq!(
        refused_by(raw_member(&f, lounge.id, f.member_principal).await),
        "room_members_principal"
    );
}

/// The SQL bounds are the Rust constants: 64 members, of which 8 agents.
#[tokio::test]
async fn room_schema_limits_bound_members_and_agents() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let agents_bound = usize::try_from(crate::domain::workflow::MAX_MESSAGE_BINDINGS_PER_CHANNEL)
        .expect("a small bound");
    let full = room(&f, "agents", f.root_id().await, &[]).await;
    for index in 0..agents_bound {
        let agent = agent_principal(f.pool(), f.company, &format!("limit-agent-{index}")).await;
        raw_member(&f, full.id, agent).await.unwrap();
    }
    let extra = agent_principal(f.pool(), f.company, "limit-agent-extra").await;
    assert_eq!(
        refused_by(raw_member(&f, full.id, extra).await),
        "room_members_limit"
    );
    // People still fit until the room holds MAX_ROOM_MEMBERS.
    let mut people = vec![f.owner_principal, f.member_principal];
    while people.len() + agents_bound < MAX_ROOM_MEMBERS + 1 {
        let (_, person) = teammate(f.pool(), f.company, "member").await;
        people.push(person);
    }
    let (last, overflow) = people.split_at(MAX_ROOM_MEMBERS - agents_bound);
    for person in last {
        raw_member(&f, full.id, *person).await.unwrap();
    }
    assert_eq!(roster(&f, full.id).await.len(), MAX_ROOM_MEMBERS);
    assert_eq!(
        refused_by(raw_member(&f, full.id, overflow[0]).await),
        "room_members_limit"
    );
    // The use case says so in words.
    let refused = channels(&f)
        .change_room_roster(
            f.owner,
            f.company,
            full.id,
            RoomRosterChange::Add(overflow[0]),
        )
        .await;
    assert!(
        matches!(&refused, Err(AppError::BadRequest(message)) if message.contains("at most")),
        "{refused:?}"
    );
}

// ---- room_grants_ ---------------------------------------------------------------------------

#[tokio::test]
async fn room_grants_follow_the_roster_exactly() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let lounge = room(&f, "exact", f.root_id().await, &[]).await;
    assert!(grants(&f, lounge.id).await.is_empty());
    let empty = revision(&f, lounge.id).await;
    raw_member(&f, lounge.id, f.member_principal).await.unwrap();
    raw_member(&f, lounge.id, f.agent_principal).await.unwrap();
    assert_eq!(
        grants(&f, lounge.id).await,
        roster_grants(&[f.member_principal, f.agent_principal])
    );
    let added = revision(&f, lounge.id).await;
    assert!(added >= empty + 2, "each roster insert moves the revision");
    sqlx::query("DELETE FROM room_members WHERE channel_id = $1 AND principal_id = $2")
        .bind(lounge.id)
        .bind(f.member_principal.as_uuid())
        .execute(f.pool())
        .await
        .unwrap();
    assert_eq!(
        grants(&f, lounge.id).await,
        roster_grants(&[f.agent_principal])
    );
    assert!(revision(&f, lounge.id).await > added);
}

#[tokio::test]
async fn room_grants_refuse_other_provenances_and_orphans() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let root = f.root_id().await;
    let lounge = room(&f, "guarded", root, &[f.member_principal]).await;
    let plain = desk(&f, "guarded-desk", root).await;
    for provenance in GrantProvenance::ALL
        .into_iter()
        .filter(|provenance| *provenance != GrantProvenance::RoomMembership)
    {
        assert_eq!(
            refused_by(raw_grant(&f, lounge.id, f.member_principal, provenance.as_str()).await),
            "channel_grants_room_provenance",
            "{provenance:?} on a room"
        );
    }
    assert_eq!(
        refused_by(raw_grant(&f, plain.id, f.member_principal, "room_membership").await),
        "channel_grants_room_provenance"
    );
    // A roster grant needs its roster row.
    assert_eq!(
        refused_by(raw_grant(&f, lounge.id, f.agent_principal, "room_membership").await),
        "channel_grants_room_provenance"
    );
    let relabel = sqlx::query(
        "UPDATE channel_principal_grants SET provenance = 'manager' WHERE channel_id = $1",
    )
    .bind(lounge.id)
    .execute(f.pool())
    .await;
    assert_eq!(refused_by(relabel), "channel_grants_room_provenance");
    // The email allowlist cannot reach a room through the generic edit either.
    let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
        .bind(f.member)
        .fetch_one(f.pool())
        .await
        .unwrap();
    let mut write = settings("guarded", root);
    write.participant_emails = Some(vec![email]);
    let bypass = ChannelPersistence::update(
        &f.persistence,
        ChannelUpdate {
            actor: WorkflowActor::authenticated(f.owner).unwrap(),
            company_id: f.company,
            channel_id: lounge.id,
            write,
        },
    )
    .await;
    assert!(bypass.is_err(), "{bypass:?}");
    assert_eq!(
        grants(&f, lounge.id).await,
        roster_grants(&[f.member_principal])
    );
}

/// The consistency check is deferred: a lone grant delete is refused when the transaction
/// commits, or when the constraint is made immediate.
#[tokio::test]
async fn room_grants_direct_delete_refused_at_commit() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let lounge = room(&f, "deferred", f.root_id().await, &[f.member_principal]).await;
    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query(
        "DELETE FROM channel_principal_grants WHERE channel_id = $1 AND capability = 'view'",
    )
    .bind(lounge.id)
    .execute(&mut *tx)
    .await
    .expect("the statement itself is accepted");
    let committed = tx.commit().await;
    assert_eq!(refused_by(committed), "room_member_grants_consistent");

    let mut tx = f.pool().begin().await.unwrap();
    sqlx::query(
        "DELETE FROM channel_principal_grants WHERE channel_id = $1 AND capability = 'participate'",
    )
    .bind(lounge.id)
    .execute(&mut *tx)
    .await
    .unwrap();
    let immediate = sqlx::query("SET CONSTRAINTS room_member_grants_consistent IMMEDIATE")
        .execute(&mut *tx)
        .await;
    assert_eq!(refused_by(immediate), "room_member_grants_consistent");
    tx.rollback().await.unwrap();
    assert_eq!(
        grants(&f, lounge.id).await,
        roster_grants(&[f.member_principal])
    );
}

/// Department membership, roles and adjacent leads reach the unit's desks, never its rooms.
#[tokio::test]
async fn room_grants_department_edits_leave_rooms_alone() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let parent = f.create("Operations", None).await;
    let unit = f.create("Support", Some(parent.id)).await;
    let lounge = room(&f, "support-room", unit.id, &[f.owner_principal]).await;
    let support_desk = desk(&f, "support-desk", unit.id).await;
    f.use_cases
        .add_member(f.owner, f.company, unit.id, f.member_principal)
        .await
        .unwrap();
    f.use_cases
        .assign_role(
            f.owner,
            f.company,
            parent.id,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: f.agent_principal,
                decider: false,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        grants(&f, lounge.id).await,
        roster_grants(&[f.owner_principal])
    );
    let desk_grants = grants(&f, support_desk.id).await;
    for principal in [f.member_principal, f.agent_principal] {
        assert!(
            desk_grants
                .iter()
                .any(
                    |(holder, capability, provenance)| *holder == principal.as_uuid()
                        && capability == "view"
                        && provenance == "department_membership"
                ),
            "the desk still derives {principal:?}: {desk_grants:?}"
        );
    }
}

// ---- room_authorization_ --------------------------------------------------------------------

/// Members read; a manager who is not a member configures but reads nothing; the owner reads
/// every room; another company sees nothing.
#[tokio::test]
async fn room_authorization_reads_members_managers_owner_and_strangers() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let lounge = room(&f, "reads", f.root_id().await, &[f.member_principal]).await;
    let cases = channels(&f);
    for (user, readable) in [(f.member, true), (f.owner, true), (f.admin, false)] {
        let viewer = viewer(&f, user).await;
        assert_eq!(
            cases
                .get_readable_channel(&viewer, f.company, lounge.id)
                .await
                .unwrap()
                .is_some(),
            readable,
            "user {user}"
        );
        assert_eq!(
            cases
                .list_readable_channels(&viewer, f.company)
                .await
                .unwrap()
                .iter()
                .any(|channel| channel.id == lounge.id),
            readable
        );
    }
    // The admin manages the root, so configuration is open to them.
    assert!(
        cases
            .get_company_channel(f.admin, f.company, lounge.id)
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        cases
            .room_members(&viewer(&f, f.admin).await, f.company, lounge.id)
            .await
            .unwrap()
            .len(),
        1
    );
    let foreign_owner: Uuid = sqlx::query_scalar("SELECT user_id FROM companies WHERE id = $1")
        .bind(f.foreign_company)
        .fetch_one(f.pool())
        .await
        .unwrap();
    let foreign = viewer(&f, foreign_owner).await;
    assert!(
        cases
            .get_readable_channel(&foreign, f.company, lounge.id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        cases
            .get_readable_channel(&foreign, f.foreign_company, lounge.id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        cases
            .room_members(&foreign, f.foreign_company, lounge.id)
            .await
            .is_err()
    );
    // The thread read surface applies the same rule: a room thread is found by members and the
    // owner, and is indistinguishable from an unknown one for the admin and a foreign viewer.
    let posted = post_as(&f, lounge.id, f.member, None).await;
    assert!(posted.accepted, "{:?}", posted.rejection);
    let thread = posted.thread.expect("the post opens a thread").id;
    let threads = crate::adapters::persistence::test_support::thread_use_cases(
        &f.persistence,
        "example.test",
    );
    for (user, readable) in [
        (f.member, true),
        (f.owner, true),
        (f.admin, false),
        (foreign_owner, false),
    ] {
        let found = threads
            .readable_thread(
                &viewer(&f, user).await,
                f.company,
                crate::entities::address::AddressTarget::Desk(lounge.id),
                thread,
            )
            .await
            .unwrap();
        assert_eq!(found.is_some(), readable, "thread read by {user}");
    }
    // An agent member reads and takes part through its own grant.
    let channel = reload(&f, lounge.id).await;
    let agent = context(f.agent_principal, CompanyMembership::Member);
    assert!(!channel.viewer_access(agent));
    raw_member(&f, lounge.id, f.agent_principal).await.unwrap();
    let channel = reload(&f, lounge.id).await;
    assert!(channel.viewer_access(agent));
    assert!(channel.participant_access(agent).authorized);
}

/// The read rule's Rust copy (`Channel::viewer_access` over `access_context_for_user`) and its
/// SQL copies (`notification_principal_can_view`, which reviewer eligibility calls, and the
/// workflow association check) agree for every provenance, email state, membership and kind.
#[tokio::test]
async fn room_authorization_equivalence_matrix() {
    use crate::application::ports::participant::PrincipalAccessPersistence;
    let Some(f) = Departments::new().await else {
        return;
    };
    let root = f.root_id().await;
    let (unverified_user, unverified) = teammate(f.pool(), f.company, "member").await;
    let (verified_user, verified) = teammate(f.pool(), f.company, "member").await;
    sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
        .bind(verified_user)
        .execute(f.pool())
        .await
        .unwrap();
    // The company admin manages every unit but holds no grant here; their account email is
    // unverified, so they read only through a principal-bound grant.
    let admin: PrincipalId = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(f.company)
    .bind(f.admin)
    .fetch_one(f.pool())
    .await
    .map(PrincipalId::new)
    .unwrap();
    let admin_verified: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT email_verified_at FROM users WHERE id = $1")
            .bind(f.admin)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert!(admin_verified.is_none());
    let people = [
        (f.owner, f.owner_principal, "owner"),
        (f.admin, admin, "admin"),
        (verified_user, verified, "verified member"),
        (unverified_user, unverified, "unverified member"),
    ];
    // Desks of units nobody else belongs to, so only the grant under test reaches them; the
    // department-membership desk's unit gains each person through the real membership writer.
    let empty_unit = f.create("Matrix", None).await.id;
    let member_unit = f.create("Matrix members", None).await.id;
    let mut checked = 0;
    for (kind, provenance) in [
        ("room", "room_membership"),
        ("desk", "department_membership"),
        ("desk", "configured_allowlist"),
        ("desk", "manager"),
        ("desk", "none"),
    ] {
        let channel = if kind == "room" {
            room(&f, "matrix-room", root, &[]).await.id
        } else {
            let unit = if provenance == "department_membership" {
                member_unit
            } else {
                empty_unit
            };
            desk(
                &f,
                &format!("matrix-{}", provenance.replace('_', "-")),
                unit,
            )
            .await
            .id
        };
        for (user, principal, label) in people {
            if provenance == "room_membership" {
                raw_member(&f, channel, principal).await.unwrap();
            } else if provenance == "department_membership" {
                f.use_cases
                    .add_member(f.owner, f.company, member_unit, principal)
                    .await
                    .unwrap();
            } else if provenance != "none" {
                raw_grant(&f, channel, principal, provenance).await.unwrap();
            }
            let loaded = reload(&f, channel).await;
            let rust = match f
                .persistence
                .access_context_for_user(f.company, user)
                .await
                .unwrap()
            {
                Some(access) => loaded.viewer_access(access),
                None => false,
            };
            let notification: bool =
                sqlx::query_scalar("SELECT notification_principal_can_view($1, $2, $3)")
                    .bind(f.company)
                    .bind(channel)
                    .bind(principal.as_uuid())
                    .fetch_one(f.pool())
                    .await
                    .unwrap();
            let mut tx = f.pool().begin().await.unwrap();
            let association =
                crate::adapters::persistence::workflow::association::authorize_association(
                    &mut tx,
                    CompanyId::new(f.company),
                    WorkflowActor::authenticated(user).unwrap(),
                    crate::application::workflow::RelatedAssociation::Channel(
                        crate::application::workflow::RelatedChannelId::new(channel),
                    ),
                )
                .await
                .is_ok();
            tx.rollback().await.unwrap();
            assert_eq!(
                (rust, notification, association),
                (rust, rust, rust),
                "{kind}/{provenance}/{label}"
            );
            let expected = matches!(
                (label, provenance),
                ("owner", _)
                    | (_, "room_membership" | "department_membership")
                    | ("verified member", "configured_allowlist" | "manager")
            );
            assert_eq!(rust, expected, "{kind}/{provenance}/{label}");
            checked += 1;
        }
    }
    // A removed member's room grant is gone with the roster, in every copy.
    let removed = room(&f, "matrix-removed", root, &[verified]).await.id;
    sqlx::query("DELETE FROM room_members WHERE channel_id = $1")
        .bind(removed)
        .execute(f.pool())
        .await
        .unwrap();
    let after: bool = sqlx::query_scalar("SELECT notification_principal_can_view($1, $2, $3)")
        .bind(f.company)
        .bind(removed)
        .bind(verified.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert!(!after);
    assert_eq!(checked, 20);
}

/// Participation through the real ingest path (product compose and mail share it): members and
/// the owner post; a non-member, and a removed member who is a party to the thread, do not. The
/// thread-party fallback still admits a party on a desk.
#[tokio::test]
async fn room_authorization_ingest_admits_the_roster_only() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let root = f.root_id().await;
    let (member_user, member) = teammate(f.pool(), f.company, "member").await;
    for user in [member_user, f.owner, f.member] {
        sqlx::query("UPDATE users SET email_verified_at = clock_timestamp() WHERE id = $1")
            .bind(user)
            .execute(f.pool())
            .await
            .unwrap();
    }
    let lounge = room(&f, "ingest", root, &[member]).await;
    let accepted = post_as(&f, lounge.id, member_user, None).await;
    assert!(
        accepted.accepted,
        "a member posts: {:?}",
        accepted.rejection
    );
    let thread = accepted.thread.unwrap().id;
    let owner = post_as(&f, lounge.id, f.owner, Some(thread)).await;
    assert!(owner.accepted, "the owner posts: {:?}", owner.rejection);
    let outsider = post_as(&f, lounge.id, f.member, None).await;
    assert!(!outsider.accepted, "a non-member is refused");
    channels(&f)
        .change_room_roster(
            f.owner,
            f.company,
            lounge.id,
            RoomRosterChange::Remove(member),
        )
        .await
        .unwrap();
    let removed = post_as(&f, lounge.id, member_user, Some(thread)).await;
    assert!(
        !removed.accepted,
        "a removed member cannot keep replying to a room thread"
    );

    // The same sequence on a desk: the party fallback admits the former member's reply.
    let unit = f.create("Fallback", None).await;
    f.use_cases
        .add_member(f.owner, f.company, unit.id, member)
        .await
        .unwrap();
    let fallback = desk(&f, "fallback-desk", unit.id).await;
    let opened = post_as(&f, fallback.id, member_user, None).await;
    assert!(opened.accepted, "{:?}", opened.rejection);
    let desk_thread = opened.thread.unwrap().id;
    f.use_cases
        .remove_member(f.owner, f.company, unit.id, member)
        .await
        .unwrap();
    let party = post_as(&f, fallback.id, member_user, Some(desk_thread)).await;
    assert!(
        party.accepted,
        "a desk still admits a party to its thread: {:?}",
        party.rejection
    );
}

/// An observed (unproven) identity that resolves to a member's principal does not speak for them
/// in a room. A member whose account email is unverified still posts and reads: their account
/// identity is a verified one, and room grants are principal-bound (09R-P01-D1 r2 S3, as built).
#[tokio::test]
async fn room_authorization_ingest_observed_identity_refused_unverified_account_posts() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let lounge = room(&f, "unproven", f.root_id().await, &[f.member_principal]).await;
    let verified: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT email_verified_at FROM users WHERE id = $1")
            .bind(f.member)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert!(
        verified.is_none(),
        "the fixture member's email is unverified"
    );
    let posted = post_as(&f, lounge.id, f.member, None).await;
    assert!(posted.accepted, "{:?}", posted.rejection);
    assert!(
        channels(&f)
            .get_readable_channel(&viewer(&f, f.member).await, f.company, lounge.id)
            .await
            .unwrap()
            .is_some()
    );
    let observed = format!("alias-{}@partner.example", Uuid::new_v4().simple());
    sqlx::query(
        "INSERT INTO participant_identities \
             (id, company_id, principal_id, transport, namespace, subject, status, claim_metadata, provenance) \
         VALUES ($1, $2, $3, 'email', 'email', $4, 'observed', \
                 '{\"kind\":\"observation\",\"version\":1}'::jsonb, 'transport_ingress')",
    )
    .bind(Uuid::new_v4())
    .bind(f.company)
    .bind(f.member_principal.as_uuid())
    .bind(&observed)
    .execute(f.pool())
    .await
    .unwrap();
    let refused = post_from(&f, lounge.id, observed, None).await.unwrap();
    assert!(
        !refused.accepted,
        "an observed identity does not speak for the member in a room"
    );
}

// ---- room_management_ -----------------------------------------------------------------------

/// Owner, admin and the owning unit's lead manage a room; a plain member and a sibling unit's
/// lead do not, and an agent never administers.
#[tokio::test]
async fn room_management_requires_managing_the_owning_unit() {
    use crate::application::ports::department::DepartmentRoleAssignment;
    let Some(f) = Departments::new().await else {
        return;
    };
    let unit = f.create("Product", None).await;
    let sibling = f.create("Sales", None).await;
    let (lead_user, lead) = teammate(f.pool(), f.company, "member").await;
    let (sibling_user, sibling_lead) = teammate(f.pool(), f.company, "member").await;
    for (department, principal) in [(unit.id, lead), (sibling.id, sibling_lead)] {
        f.use_cases
            .assign_role(
                f.owner,
                f.company,
                department,
                DepartmentRoleAssignment {
                    role: DepartmentRole::Lead,
                    principal,
                    decider: false,
                },
            )
            .await
            .unwrap();
    }
    let cases = channels(&f);
    let create = |user: Uuid, slug: &'static str| {
        let cases = cases.clone();
        let company = f.company;
        let unit = unit.id;
        async move {
            cases
                .create_room(
                    user,
                    company,
                    RoomCreate {
                        settings: settings(slug, unit),
                        members: Vec::new(),
                    },
                )
                .await
        }
    };
    for (user, slug) in [
        (f.owner, "by-owner"),
        (f.admin, "by-admin"),
        (lead_user, "by-lead"),
    ] {
        create(user, slug)
            .await
            .expect("a manager of the unit creates a room");
    }
    for (user, slug) in [(f.member, "by-member"), (sibling_user, "by-sibling")] {
        assert!(create(user, slug).await.is_err(), "{slug}");
    }
    let lounge = room(&f, "managed", unit.id, &[]).await;
    for user in [f.member, sibling_user] {
        assert!(
            cases
                .change_room_roster(
                    user,
                    f.company,
                    lounge.id,
                    RoomRosterChange::Add(f.member_principal)
                )
                .await
                .is_err()
        );
    }
    cases
        .change_room_roster(
            lead_user,
            f.company,
            lounge.id,
            RoomRosterChange::Add(f.member_principal),
        )
        .await
        .unwrap();
    // Roster commands address rooms only; another company's actor finds nothing.
    let plain = desk(&f, "not-a-room", unit.id).await;
    assert!(matches!(
        cases
            .change_room_roster(
                f.owner,
                f.company,
                plain.id,
                RoomRosterChange::Add(f.member_principal)
            )
            .await,
        Err(AppError::NotFound(_))
    ));
    let foreign_owner: Uuid = sqlx::query_scalar("SELECT user_id FROM companies WHERE id = $1")
        .bind(f.foreign_company)
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert!(
        cases
            .change_room_roster(
                foreign_owner,
                f.foreign_company,
                lounge.id,
                RoomRosterChange::Remove(f.member_principal)
            )
            .await
            .is_err()
    );
    // A created room includes its creator only when listed.
    assert_eq!(
        roster(&f, lounge.id).await,
        vec![f.member_principal.as_uuid()]
    );
}

/// The generic channel edit keeps a room a room: no allowlist, public intake, third parties or
/// move; name and address edits move the revision and are audited.
#[tokio::test]
async fn room_management_generic_edits_cannot_open_a_room() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let unit = f.create("Product", None).await;
    let other = f.create("Sales", None).await;
    let lounge = room(&f, "closed", unit.id, &[f.member_principal]).await;
    let cases = channels(&f);
    let edit = |write: ChannelWrite| {
        let cases = cases.clone();
        let (owner, company, id) = (f.owner, f.company, lounge.id);
        async move { cases.update_channel(owner, company, id, write, true).await }
    };
    let mut public = settings("closed", unit.id);
    public.participant_emails = Some(vec!["@public".into()]);
    let mut allowlist = settings("closed", unit.id);
    allowlist.participant_emails = Some(vec!["guest@example.com".into()]);
    let mut third = settings("closed", unit.id);
    third.add_3rd_party = true;
    let moved = settings("closed", other.id);
    for write in [public, allowlist, third, moved] {
        assert!(
            matches!(edit(write).await, Err(AppError::BadRequest(_))),
            "a room stays closed"
        );
    }
    let before = revision(&f, lounge.id).await;
    let mut renamed = settings("closed-renamed", unit.id);
    renamed.name = "Renamed room".into();
    let saved = edit(renamed).await.unwrap();
    assert_eq!(saved.kind, ChannelKind::Room);
    assert_eq!(
        revision(&f, lounge.id).await,
        before + 1,
        "a room edit moves the revision one step, as a desk edit does"
    );
    assert_eq!(
        grants(&f, lounge.id).await,
        roster_grants(&[f.member_principal])
    );
}

/// Every room change is one administration row of the owning unit, with the acting role.
#[tokio::test]
async fn room_management_audits_every_change() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let unit = f.create("Product", None).await;
    let lounge = room(&f, "audited", unit.id, &[f.member_principal]).await;
    let cases = channels(&f);
    cases
        .change_room_roster(
            f.admin,
            f.company,
            lounge.id,
            RoomRosterChange::Add(f.agent_principal),
        )
        .await
        .unwrap();
    cases
        .change_room_roster(
            f.owner,
            f.company,
            lounge.id,
            RoomRosterChange::Remove(f.member_principal),
        )
        .await
        .unwrap();
    let mut renamed = settings("audited", unit.id);
    renamed.name = "A".repeat(200);
    cases
        .update_channel(f.owner, f.company, lounge.id, renamed, false)
        .await
        .unwrap();
    // Nothing retained, so the room deletes.
    cases
        .delete_channel(f.owner, f.company, lounge.id)
        .await
        .unwrap();
    // (transition, room, principal, acting role, label truncated)
    type AuditRow = (
        String,
        Option<Uuid>,
        Option<Uuid>,
        Option<String>,
        Option<bool>,
    );
    let rows: Vec<AuditRow> = sqlx::query_as(
        "SELECT transition_kind, channel_id, principal_id, acting_role, \
                    (channel_label->>'truncated')::boolean \
               FROM department_administration_events \
              WHERE company_id = $1 AND department_id = $2 AND transition_kind LIKE 'room%' \
              ORDER BY created_at, transition_kind",
    )
    .bind(f.company)
    .bind(unit.id.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap();
    let kinds: Vec<&str> = rows.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(
        kinds,
        vec![
            "room_created",
            "room_member_added",
            "room_member_added",
            "room_member_removed",
            "room_updated",
            "room_deleted",
        ]
    );
    assert!(rows.iter().all(|row| row.1 == Some(lounge.id)));
    assert_eq!(rows[2].2, Some(f.agent_principal.as_uuid()));
    assert_eq!(rows[2].3.as_deref(), Some("admin"));
    assert_eq!(rows[3].3.as_deref(), Some("owner"));
    assert_eq!(
        rows[4].4,
        Some(true),
        "a long name is truncated in the label"
    );
    let history = f
        .use_cases
        .administration_history(f.owner, f.company, unit.id)
        .await
        .unwrap();
    assert!(history.iter().any(|entry| {
        entry.action == crate::entities::department::DepartmentAdministrationAction::RoomDeleted
            && entry
                .room
                .as_deref()
                .is_some_and(|room| room.ends_with('…'))
    }));
}

// ---- room_retirement_ -----------------------------------------------------------------------

/// Removing a member revokes their grants and withdraws their notices in the same commit.
#[tokio::test]
async fn room_retirement_removal_revokes_grants_and_notices() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let lounge = room(&f, "notices", f.root_id().await, &[f.member_principal]).await;
    let event: Uuid = sqlx::query_scalar(
        "INSERT INTO notification_events (company_id, source_kind, source_id, action_kind, \
           source_generation) VALUES ($1, 'delivery', $2, 'delivery_failure', 1) RETURNING id",
    )
    .bind(f.company)
    .bind(Uuid::new_v4())
    .fetch_one(f.pool())
    .await
    .unwrap();
    let notification: Uuid = sqlx::query_scalar(
        "INSERT INTO notifications (company_id, recipient_user_id, recipient_principal_id, \
           event_id, source_kind, source_id, action_kind, source_generation, channel_id) \
         SELECT company_id, $2, $3, id, source_kind, source_id, action_kind, source_generation, $4 \
           FROM notification_events WHERE id = $1 RETURNING id",
    )
    .bind(event)
    .bind(f.member)
    .bind(f.member_principal.as_uuid())
    .bind(lounge.id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    channels(&f)
        .change_room_roster(
            f.owner,
            f.company,
            lounge.id,
            RoomRosterChange::Remove(f.member_principal),
        )
        .await
        .unwrap();
    assert!(grants(&f, lounge.id).await.is_empty());
    let state: String = sqlx::query_scalar("SELECT state FROM notifications WHERE id = $1")
        .bind(notification)
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert_eq!(state, "withdrawn");
    assert!(matches!(
        channels(&f)
            .change_room_roster(
                f.owner,
                f.company,
                lounge.id,
                RoomRosterChange::Remove(f.member_principal)
            )
            .await,
        Err(AppError::NotFound(_))
    ));
}

/// Leaving the company removes every room membership; rejoining (same principal, new
/// incarnation) revives none. Deleting an agent removes its memberships too.
#[tokio::test]
async fn room_retirement_leaving_and_rejoining_revives_nothing() {
    use crate::use_cases::agent::AgentPersistence;
    use crate::use_cases::company_invite::CompanyInvitePersistence;
    let Some(f) = Departments::new().await else {
        return;
    };
    let draft = agent_principal(f.pool(), f.company, "room-draft").await;
    let lounge = room(
        &f,
        "leavers",
        f.root_id().await,
        &[f.member_principal, draft],
    )
    .await;
    let before = revision(&f, lounge.id).await;
    CompanyInvitePersistence::remove_member(
        &f.persistence,
        crate::use_cases::company_invite::RemoveCompanyMember {
            actor_id: f.owner,
            company_id: f.company,
            member_user_id: f.member,
        },
    )
    .await
    .unwrap();
    assert_eq!(roster(&f, lounge.id).await, vec![draft.as_uuid()]);
    assert_eq!(grants(&f, lounge.id).await, roster_grants(&[draft]));
    assert!(revision(&f, lounge.id).await > before);
    let rejoined = crate::adapters::persistence::test_support::insert_root_member(
        f.pool(),
        CompanyId::new(f.company),
        f.member,
        crate::entities::company_member::CompanyAccessRole::Member,
        AccessLevel::PUBLIC,
    )
    .await;
    assert_eq!(rejoined, f.member_principal, "rejoin keeps the principal");
    assert_eq!(roster(&f, lounge.id).await, vec![draft.as_uuid()]);
    assert!(
        !reload(&f, lounge.id)
            .await
            .viewer_access(context(f.member_principal, CompanyMembership::Member))
    );
    let agent: Uuid = sqlx::query_scalar("SELECT agent_id FROM principals WHERE id = $1")
        .bind(draft.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap();
    AgentPersistence::delete(&f.persistence, agent)
        .await
        .unwrap();
    assert!(roster(&f, lounge.id).await.is_empty());
    assert!(grants(&f, lounge.id).await.is_empty());
}

/// Deletion stays conservative: retained history blocks deleting a room, and a room blocks
/// deleting its unit. Company teardown removes every room row.
#[tokio::test]
async fn room_retirement_room_unit_and_company_deletion() {
    let Some(database) = own_database().await else {
        return;
    };
    let f = Departments::on(database.pool.clone()).await;
    let unit = f.create("Temporary", None).await;
    let lounge = room(&f, "kept", unit.id, &[f.member_principal]).await;
    f.drop_desk(unit.id).await;
    assert!(
        f.use_cases
            .delete_department(f.owner, f.company, unit.id)
            .await
            .is_err(),
        "a unit that owns a room is not deleted"
    );
    post_as(&f, lounge.id, f.owner, None).await;
    assert!(matches!(
        channels(&f)
            .delete_channel(f.owner, f.company, lounge.id)
            .await,
        Err(AppError::Conflict(_))
    ));
    let empty = room(&f, "empty", unit.id, &[f.member_principal]).await;
    channels(&f)
        .delete_channel(f.owner, f.company, empty.id)
        .await
        .unwrap();
    assert!(roster(&f, empty.id).await.is_empty());
    assert!(grants(&f, empty.id).await.is_empty());

    sqlx::query("DELETE FROM companies WHERE id = $1")
        .bind(f.company)
        .execute(f.pool())
        .await
        .expect("company teardown includes rooms");
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM room_members WHERE company_id = $1")
        .bind(f.company)
        .fetch_one(f.pool())
        .await
        .unwrap();
    assert_eq!(left, 0);
}

/// A room roster in a goal unit does not confer the goal's rollup.
#[tokio::test]
async fn room_goal_visibility_not_from_room_roster() {
    use crate::application::ports::department::GoalWrite;
    let Some(f) = Departments::new().await else {
        return;
    };
    let goal = f
        .use_cases
        .create_department(
            f.owner,
            f.company,
            DepartmentWrite {
                goal: Some(GoalWrite {
                    target_date: None,
                    sponsors: vec![f.owner_principal],
                }),
                ..f.write("Launch", None)
            },
            None,
        )
        .await
        .unwrap();
    let (guest_user, guest) = teammate(f.pool(), f.company, "member").await;
    room(&f, "launch-room", goal.id, &[guest]).await;
    let through_port = f
        .departments
        .goal_visible(guest_user, CompanyId::new(f.company), goal.id)
        .await
        .unwrap();
    assert!(!through_port, "a room roster does not show the goal rollup");
}
