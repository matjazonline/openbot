use super::*;
#[path = "bindings.rs"]
mod bindings;
#[path = "ingress.rs"]
mod ingress;
#[path = "rejoin.rs"]
mod rejoin;
use crate::{
    application::ports::participant::PrincipalAccessPersistence,
    entities::{
        company_member::CompanyMembership,
        participant::{Principal, PrincipalAccessContext, PrincipalGrantAuthority, PrincipalKind},
        transport::PrincipalId,
    },
    use_cases::agent::{AgentPersistence, AgentWrite},
};

async fn principal(f: &Fixture, id: Uuid) -> Principal {
    f.persistence
        .principal_by_id(f.company.id, PrincipalId::new(id))
        .await
        .unwrap()
        .unwrap()
}

async fn agent_principal(f: &Fixture) -> Uuid {
    let agent = AgentPersistence::create(
        &f.persistence,
        f.company.id,
        AgentWrite {
            name: "Direct agent".into(),
            slug: "direct-agent".into(),
            ..AgentWrite::default()
        },
    )
    .await
    .unwrap();
    sqlx::query_scalar("SELECT id FROM principals WHERE company_id = $1 AND agent_id = $2")
        .bind(f.company.id)
        .bind(agent.id)
        .fetch_one(f.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn direct_thread_policy_sql_matches_domain_for_live_and_archived_targets() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (member, name) = account(&f.persistence, "direct_member").await;
    let person = f.join(member, &name).await;
    let (teammate, name) = account(&f.persistence, "direct_teammate").await;
    f.join(teammate, &name).await;
    let (admin, name) = account(&f.persistence, "direct_admin").await;
    f.join(admin, &name).await;
    sqlx::query("INSERT INTO department_roles (company_id, department_id, principal_id, role) SELECT member.company_id, member.department_id, member.principal_id, 'admin' FROM department_members AS member WHERE member.company_id = $1 AND member.root_user_id = $2 ON CONFLICT DO NOTHING")
        .bind(f.company.id)
        .bind(admin)
        .execute(f.pool())
        .await
        .unwrap();
    let agent = agent_principal(&f).await;
    let mut viewers = Vec::new();
    for user in [f.owner, member, teammate, admin] {
        viewers.push(
            f.persistence
                .access_context_for_user(f.company.id, user)
                .await
                .unwrap()
                .unwrap(),
        );
    }
    viewers.push(PrincipalAccessContext {
        principal_id: None,
        membership: CompanyMembership::None,
        access_level: crate::entities::access_level::AccessLevel::PUBLIC,
        grant_authority: PrincipalGrantAuthority::Available,
    });
    for (target, public, retired) in [
        (person, false, false),
        (agent, false, false),
        (agent, true, false),
        (person, false, true),
    ] {
        if retired {
            f.persistence
                .remove_member(crate::use_cases::company_invite::RemoveCompanyMember {
                    actor_id: f.company.user_id,
                    company_id: f.company.id,
                    member_user_id: member,
                })
                .await
                .unwrap();
        } else if target == agent {
            sqlx::query(
                "UPDATE principals SET open_to_public = $3 WHERE company_id = $1 AND id = $2",
            )
            .bind(f.company.id)
            .bind(agent)
            .bind(public)
            .execute(f.pool())
            .await
            .unwrap();
        }
        let target = principal(&f, target).await;
        for viewer in &viewers {
            // Retirement also removes the source's live membership. Rehydrate that context rather
            // than accidentally asserting authority from the saved pre-removal actor.
            let current = if retired && viewer.principal_id == Some(target.id) {
                PrincipalAccessContext::external(target.id)
            } else {
                *viewer
            };
            let (can_view, can_write): (bool, bool) = sqlx::query_as(
                "SELECT principal_direct_can_view($1,$2,$3), principal_direct_can_participate($1,$2,$3,NULL)",
            ).bind(f.company.id).bind(target.id.as_uuid())
                .bind(current.principal_id.map(PrincipalId::as_uuid))
                .fetch_one(f.pool()).await.unwrap();
            assert_eq!(
                can_view,
                target.direct_viewer_access(current),
                "target {target:?}, actor {current:?}"
            );
            assert_eq!(
                can_write,
                target.direct_access(current).authorized,
                "target {target:?}, actor {current:?}"
            );
        }
    }
}

#[tokio::test]
async fn direct_thread_personal_ownership_survives_removal_rejoin_and_email_reuse() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let (user, name) = account(&f.persistence, "direct_owner").await;
    let email = email_of(f.pool(), user).await;
    let original = f.join(user, &name).await;
    let stored = principal(&f, original).await;
    assert_eq!(stored.historical_person_user_id, Some(user));
    f.persistence
        .remove_member(crate::use_cases::company_invite::RemoveCompanyMember {
            actor_id: f.company.user_id,
            company_id: f.company.id,
            member_user_id: user,
        })
        .await
        .unwrap();
    let archived = principal(&f, original).await;
    assert_eq!(archived.kind, PrincipalKind::External);
    assert_eq!(archived.user_id, None);
    assert_eq!(archived.historical_person_user_id, Some(user));
    for forged in [None, Some(Uuid::new_v4())] {
        let mut transaction = f.pool().begin().await.unwrap();
        let error = sqlx::query(
            "UPDATE principals SET historical_person_user_id=$3 WHERE company_id=$1 AND id=$2",
        )
        .bind(f.company.id)
        .bind(original)
        .bind(forged)
        .execute(&mut *transaction)
        .await
        .unwrap_err();
        assert_eq!(
            refused_by(error),
            ("23514".into(), "principals_historical_person_owner".into())
        );
        transaction.rollback().await.unwrap();
    }
    assert_eq!(
        f.join(user, &name).await,
        original,
        "same account restores its own principal"
    );

    HostAccountDeletion::delete_user_account(&f.persistence, user)
        .await
        .unwrap();
    let replacement_name = format!("replacement_{}", Uuid::new_v4().simple());
    f.persistence
        .create_user(&replacement_name, &email, "hash")
        .await
        .unwrap();
    let replacement = f.persistence.get_by_email(&email).await.unwrap().unwrap();
    let new_principal = f.join(replacement.id, &replacement_name).await;
    assert_ne!(
        new_principal, original,
        "reused email does not transfer personal targets"
    );
    assert_eq!(
        principal(&f, original).await.historical_person_user_id,
        Some(user)
    );
    assert_eq!(
        principal(&f, new_principal).await.historical_person_user_id,
        Some(replacement.id)
    );
    let mut transaction = f.pool().begin().await.unwrap();
    let error = sqlx::query(
        "UPDATE principals SET kind='person', user_id=$3 WHERE company_id=$1 AND id=$2",
    )
    .bind(f.company.id)
    .bind(original)
    .bind(replacement.id)
    .execute(&mut *transaction)
    .await
    .unwrap_err();
    assert_eq!(
        refused_by(error),
        ("23514".into(), "principals_historical_person_owner".into())
    );
    transaction.rollback().await.unwrap();
}

#[tokio::test]
async fn direct_public_settings_principal_round_trip_revision_and_kind_constraint() {
    let Some(f) = Fixture::new().await else {
        return;
    };
    let id = agent_principal(&f).await;
    let initial = principal(&f, id).await;
    assert!(!initial.open_to_public);
    sqlx::query("UPDATE principals SET open_to_public = true WHERE company_id=$1 AND id=$2")
        .bind(f.company.id)
        .bind(id)
        .execute(f.pool())
        .await
        .unwrap();
    let opened = principal(&f, id).await;
    assert!(opened.open_to_public);
    assert_eq!(opened.settings_revision, initial.settings_revision + 1);
    sqlx::query("UPDATE principals SET open_to_public = true WHERE company_id=$1 AND id=$2")
        .bind(f.company.id)
        .bind(id)
        .execute(f.pool())
        .await
        .unwrap();
    assert_eq!(
        principal(&f, id).await.settings_revision,
        opened.settings_revision
    );
    sqlx::query("UPDATE principals SET open_to_public = false WHERE company_id=$1 AND id=$2")
        .bind(f.company.id)
        .bind(id)
        .execute(f.pool())
        .await
        .unwrap();
    assert!(!principal(&f, id).await.open_to_public);
    let owner = f.principal_of(f.owner).await;
    let error =
        sqlx::query("UPDATE principals SET open_to_public=true WHERE company_id=$1 AND id=$2")
            .bind(f.company.id)
            .bind(owner)
            .execute(f.pool())
            .await
            .unwrap_err();
    assert_eq!(
        refused_by(error),
        ("23514".into(), "principals_public_agent_check".into())
    );
    assert!(
        f.persistence
            .principal_by_id(Uuid::new_v4(), PrincipalId::new(id))
            .await
            .unwrap()
            .is_none()
    );
    let before = principal(&f, owner).await.settings_revision;
    f.persistence
        .rename_person_address(f.owner, f.company.id, &ChannelSlug::from("new-owner"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(principal(&f, owner).await.settings_revision, before + 1);
}

async fn lock_rejoin_prefix(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    company: Uuid,
    user: Uuid,
) {
    sqlx::query("SET LOCAL lock_timeout='5s'")
        .execute(&mut **transaction)
        .await
        .unwrap();
    sqlx::query("SELECT id FROM users WHERE id=$1 FOR SHARE")
        .bind(user)
        .execute(&mut **transaction)
        .await
        .unwrap();
    sqlx::query("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
        .bind(company)
        .execute(&mut **transaction)
        .await
        .unwrap();
}

#[tokio::test]
async fn direct_competing_personal_rejoin_claimants_restore_one_lifetime_target() {
    let Some(f) = Fixture::isolated().await else {
        return;
    };
    let (user, name) = account(&f.persistence, "rejoin").await;
    let old_email = email_of(f.pool(), user).await;
    let original = f.join(user, &name).await;
    f.persistence
        .remove_member(crate::use_cases::company_invite::RemoveCompanyMember {
            actor_id: f.company.user_id,
            company_id: f.company.id,
            member_user_id: user,
        })
        .await
        .unwrap();
    let email = EmailAddress::from(format!(
        "rejoin-new-{}@example.test",
        Uuid::new_v4().simple()
    ));
    rejoin::change_email(&f, user, &email).await;
    let mut first = f.pool().begin().await.unwrap();
    lock_rejoin_prefix(&mut first, f.company.id, user).await;
    let one = create_person_principal_on(&mut first, f.company.id, user, &name, &email)
        .await
        .unwrap();
    root_membership_on(&mut first, f.company.id, one)
        .await
        .unwrap();
    let pool = f.pool().clone();
    let company = f.company.id;
    let second = tokio::spawn(async move {
        let mut transaction = pool.begin().await.unwrap();
        lock_rejoin_prefix(&mut transaction, company, user).await;
        let id = create_person_principal_on(&mut transaction, company, user, &name, &email)
            .await
            .unwrap();
        root_membership_on(&mut transaction, company, id)
            .await
            .unwrap();
        transaction.commit().await.unwrap();
        id
    });
    wait_until_a_backend_is_blocked(f.pool()).await;
    assert!(
        !second.is_finished(),
        "the competing production resolver must wait for ownership"
    );
    first.commit().await.unwrap();
    let two = second.await.unwrap();
    assert_eq!(one.as_uuid(), original);
    assert_eq!(two, one);
    assert_eq!(f.addresses_of(original).await.len(), 1);
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM principals WHERE company_id=$1 AND historical_person_user_id=$2",
    )
    .bind(f.company.id)
    .bind(user)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(count, 1);
    let old_identity = EmailIdentity::parse(EmailAddress::from(old_email))
        .unwrap()
        .qualify_default();
    assert_eq!(
        f.persistence
            .access_context_for_identity(f.company.id, &old_identity)
            .await
            .unwrap()
            .membership,
        CompanyMembership::None,
    );
}

#[tokio::test]
async fn direct_thread_native_owner_shape_rejects_null_person_and_historical_system() {
    // Trigger changes affect the entire table, so this test owns its migrated database.
    let Some(f) = Fixture::isolated().await else {
        return;
    };
    let (user, _) = account(&f.persistence, "native_owner").await;
    for (kind, live, historical) in [("person", Some(user), None), ("system", None, Some(user))] {
        let mut transaction = f.pool().begin().await.unwrap();
        sqlx::query("ALTER TABLE principals DISABLE TRIGGER principals_direct_settings")
            .execute(&mut *transaction)
            .await
            .unwrap();
        let error = sqlx::query("INSERT INTO principals(id,company_id,kind,user_id,historical_person_user_id,display_label) VALUES($1,$2,$3,$4,$5,'invalid')")
            .bind(Uuid::new_v4()).bind(f.company.id).bind(kind).bind(live).bind(historical)
            .execute(&mut *transaction).await.unwrap_err();
        assert_eq!(
            refused_by(error),
            ("23514".into(), "principals_historical_person_check".into())
        );
        transaction.rollback().await.unwrap();
    }
}

/// Plan 11 04F part 1: an agent's direct threads are read only by their participants and the
/// company owner (never by an uninvolved teammate, even a root admin); inbox thread listings
/// return only the viewer's own threads unless the viewer is the owner.
#[tokio::test]
async fn agent_thread_view_restricts_direct_threads_to_participants_and_owner() {
    use crate::adapters::persistence::test_support::thread_use_cases;
    use crate::entities::{address::AddressTarget, user::Viewer};
    use crate::use_cases::thread::{InboxReadScope, ThreadReadScope};

    let Some(f) = Fixture::new().await else {
        return;
    };
    let agent = agent_principal(&f).await;
    let agent_id = PrincipalId::new(agent);
    let (person_a, name_a) = account(&f.persistence, "agent_view_a").await;
    let principal_a = f.join(person_a, &name_a).await;
    let (admin_b, name_b) = account(&f.persistence, "agent_view_b").await;
    let principal_b = f.join(admin_b, &name_b).await;
    // Give `admin_b` root admin role: still not allowed to read `person_a`'s thread with `agent`.
    sqlx::query(
        "INSERT INTO department_roles (company_id, department_id, principal_id, role) \
         SELECT company_id, id, $2, 'admin' FROM departments WHERE company_id = $1 AND is_root \
         ON CONFLICT DO NOTHING",
    )
    .bind(f.company.id)
    .bind(principal_b)
    .execute(f.pool())
    .await
    .unwrap();

    // Create two threads on `agent`: T1 with `person_a`, T2 with `admin_b`.
    let t1 = Uuid::new_v4();
    let t2 = Uuid::new_v4();
    for (tid, subject, part) in [(t1, "Thread A", principal_a), (t2, "Thread B", principal_b)] {
        sqlx::query(
            "INSERT INTO threads (id, company_id, principal_id, subject) VALUES ($1, $2, $3, $4)",
        )
        .bind(tid)
        .bind(f.company.id)
        .bind(agent)
        .bind(subject)
        .execute(f.pool())
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO thread_principals (company_id, target_principal_id, thread_id, principal_id, role) \
             VALUES ($1, $2, $3, $4, 'participant')",
        )
        .bind(f.company.id)
        .bind(agent)
        .bind(tid)
        .bind(part)
        .execute(f.pool())
        .await
        .unwrap();
    }

    // 1. SQL `direct_thread_can_view`: participant + owner true; uninvolved admin false.
    let owner_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(f.company.id)
    .bind(f.owner)
    .fetch_one(f.pool())
    .await
    .unwrap();
    for (viewer_p, thread, expected) in [
        (principal_a, t1, true),
        (principal_a, t2, false),
        (principal_b, t1, false),
        (principal_b, t2, true),
        (owner_principal, t1, true),
        (owner_principal, t2, true),
    ] {
        let can: bool = sqlx::query_scalar("SELECT public.direct_thread_can_view($1,$2,$3,$4)")
            .bind(f.company.id)
            .bind(agent)
            .bind(thread)
            .bind(viewer_p)
            .fetch_one(f.pool())
            .await
            .unwrap();
        assert_eq!(can, expected, "viewer={viewer_p} thread={thread}");
    }

    // 2. Application `ThreadUseCases`: `readable_thread`, `get_thread_history`, `list_inbox_threads`.
    let cases = thread_use_cases(&f.persistence, "agents.test");
    let pool = f.pool().clone();
    let viewer_of = |user: Uuid| {
        let pool = pool.clone();
        async move {
            let email: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
                .bind(user)
                .fetch_one(&pool)
                .await
                .unwrap();
            Viewer {
                user_id: user,
                email: email.into(),
                email_verified_at: Some(chrono::Utc::now()),
            }
        }
    };
    let va = viewer_of(person_a).await;
    let vb = viewer_of(admin_b).await;
    let vo = viewer_of(f.owner).await;

    let scope = |tid: Uuid| ThreadReadScope {
        inbox: InboxReadScope {
            company_id: f.company.id,
            target: AddressTarget::Principal(agent_id),
        },
        thread_id: tid,
    };
    assert!(
        cases
            .readable_thread(&va, f.company.id, AddressTarget::Principal(agent_id), t1)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        cases
            .readable_thread(&va, f.company.id, AddressTarget::Principal(agent_id), t2)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        cases
            .readable_thread(&vb, f.company.id, AddressTarget::Principal(agent_id), t1)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        cases
            .readable_thread(&vb, f.company.id, AddressTarget::Principal(agent_id), t2)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        cases
            .readable_thread(&vo, f.company.id, AddressTarget::Principal(agent_id), t1)
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        cases
            .readable_thread(&vo, f.company.id, AddressTarget::Principal(agent_id), t2)
            .await
            .unwrap()
            .is_some()
    );

    assert!(matches!(
        cases.get_thread_history(&vb, scope(t1)).await,
        Err(AppError::NotFound(_))
    ));
    assert!(cases.get_thread_history(&va, scope(t1)).await.is_ok());

    let inbox_scope = InboxReadScope {
        company_id: f.company.id,
        target: AddressTarget::Principal(agent_id),
    };
    let list_a: Vec<Uuid> = cases
        .list_inbox_threads(&va, inbox_scope, None, 20)
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .collect();
    let list_b: Vec<Uuid> = cases
        .list_inbox_threads(&vb, inbox_scope, None, 20)
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .collect();
    let list_o: Vec<Uuid> = cases
        .list_inbox_threads(&vo, inbox_scope, None, 20)
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .collect();
    assert_eq!(list_a, vec![t1]);
    assert_eq!(list_b, vec![t2]);
    assert_eq!(list_o.len(), 2);
}

/// Plan 11 04F part 2: a person writes to a private agent's direct address only when
/// `request_allowance` admits them from an active unit they belong to — no owner bypass on a
/// grandchild unit's private agent; adding a request rule admits a person in an unrelated unit.
#[tokio::test]
async fn request_person_requires_allowance_for_private_agent_without_owner_bypass() {
    use crate::adapters::persistence::test_support::{department_use_cases, thread_use_cases};
    use crate::application::ports::department::{DepartmentRoleAssignment, DepartmentWrite};
    use crate::entities::{access_level::AccessLevel, department::DepartmentRole, user::Viewer};

    let Some(f) = Fixture::new().await else {
        return;
    };
    let departments = department_use_cases(&f.persistence);
    let billing = departments
        .create_department(
            f.owner,
            f.company.id,
            DepartmentWrite {
                name: "Billing".into(),
                slug: "billing".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let billing_sub = departments
        .create_department(
            f.owner,
            f.company.id,
            DepartmentWrite {
                name: "Billing Sub".into(),
                slug: "billing-sub".into(),
                parent_id: Some(billing),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;
    let support = departments
        .create_department(
            f.owner,
            f.company.id,
            DepartmentWrite {
                name: "Support".into(),
                slug: "support".into(),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .id;

    // Private agent homed in `billing_sub` (grandchild of root, so owner is 2 steps above).
    let agent = agent_principal(&f).await;
    departments
        .add_member(f.owner, f.company.id, billing_sub, PrincipalId::new(agent))
        .await
        .unwrap();

    // Person P in unrelated unit `support`; `billing_lead` heads `billing` (1 step above).
    let (person_p, name_p) = account(&f.persistence, "req_person_support").await;
    let principal_p = f.join(person_p, &name_p).await;
    departments
        .add_member(
            f.owner,
            f.company.id,
            support,
            PrincipalId::new(principal_p),
        )
        .await
        .unwrap();

    let (billing_lead, name_l) = account(&f.persistence, "req_person_parent_lead").await;
    let principal_lead = f.join(billing_lead, &name_l).await;
    departments
        .assign_role(
            f.owner,
            f.company.id,
            billing,
            DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: PrincipalId::new(principal_lead),
                decider: false,
            },
        )
        .await
        .unwrap();

    let owner_principal: Uuid = sqlx::query_scalar(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = $2 AND kind = 'person'",
    )
    .bind(f.company.id)
    .bind(f.owner)
    .fetch_one(f.pool())
    .await
    .unwrap();

    let pool = f.pool().clone();
    let company_id = f.company.id;
    let can_write = |writer: Uuid| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, bool>(
                "SELECT public.principal_direct_can_participate($1, $2, $3, NULL)",
            )
            .bind(company_id)
            .bind(agent)
            .bind(writer)
            .fetch_one(&pool)
            .await
            .unwrap()
        }
    };

    // 1. Before any request rule:
    //    - `person_p` (unrelated unit `support`) is REFUSED.
    //    - `owner` (only in root, 2 steps above `billing_sub`) is REFUSED (no owner bypass!).
    //    - `billing_lead` (direct parent head of `billing_sub`) is ADMITTED.
    assert!(
        !can_write(principal_p).await,
        "unrelated unit person refused"
    );
    assert!(
        !can_write(owner_principal).await,
        "owner 2 steps above gets no owner bypass on private sub-unit agent"
    );
    assert!(
        can_write(principal_lead).await,
        "parent head 1 step above is admitted by default request_allowance"
    );

    // `direct_inboxes` also hides the private agent from `person_p` before the rule.
    let cases = thread_use_cases(&f.persistence, "agents.test");
    let email_p: String = sqlx::query_scalar("SELECT email FROM users WHERE id = $1")
        .bind(person_p)
        .fetch_one(f.pool())
        .await
        .unwrap();
    let viewer_p = Viewer {
        user_id: person_p,
        email: email_p.into(),
        email_verified_at: Some(chrono::Utc::now()),
    };
    let before_inboxes = cases.direct_inboxes(&viewer_p, f.company.id).await.unwrap();
    assert!(
        !before_inboxes.iter().any(|inbox| inbox.target()
            == crate::entities::address::AddressTarget::Principal(PrincipalId::new(agent))),
        "private agent must be excluded from direct_inboxes without rule"
    );

    // 2. Add a request rule on `billing_sub` admitting `support`: `person_p` is now admitted
    //    and sees the agent in `direct_inboxes`.
    departments
        .set_request_rule(f.owner, f.company.id, billing_sub, support, AccessLevel::L1)
        .await
        .unwrap();
    assert!(
        can_write(principal_p).await,
        "person in unit with request rule is admitted"
    );
    let after_inboxes = cases.direct_inboxes(&viewer_p, f.company.id).await.unwrap();
    assert!(
        after_inboxes.iter().any(|inbox| inbox.target()
            == crate::entities::address::AddressTarget::Principal(PrincipalId::new(agent))),
        "private agent appears in direct_inboxes once request rule exists"
    );

    // 3. Public agent (`open_to_public = true`) stays open to everyone (including owner).
    sqlx::query("UPDATE principals SET open_to_public = true WHERE company_id = $1 AND id = $2")
        .bind(f.company.id)
        .bind(agent)
        .execute(f.pool())
        .await
        .unwrap();
    assert!(can_write(owner_principal).await);
}
