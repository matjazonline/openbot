//! Plan 11 p02 gate D2: what admission freezes for an agent whose memory an owner keeps private.
//! Production admission and the production setter; only the company gate is held by the test.
use super::direct::direct_binding;
use super::*;
use crate::application::agent::AgentRevisionSelection;
use crate::application::memory::{MemoryPrivacyChange, MemorySettingsStore, NamespaceOwner};
use crate::application::workflow::memory_tools::{MemorySaveTarget, memory_write_scope};
use crate::entities::agent_capability::AgentId;
use sqlx::Connection;
use std::time::Duration;

async fn enable(f: &RoleFixture) {
    f.p()
        .enable_memory(
            f.company(),
            f.admission.binding.target.actor,
            0,
            Uuid::new_v4(),
        )
        .await
        .unwrap();
}

fn change(agent: Uuid, private: bool, expected_revision: i64) -> MemoryPrivacyChange {
    MemoryPrivacyChange {
        agent,
        private,
        reason: "Memory privacy pilot".into(),
        expected_revision,
    }
}

async fn set(f: &RoleFixture, private: bool, expected_revision: i64) {
    f.p()
        .set_memory_privacy(
            f.company(),
            f.admission.binding.target.actor,
            &change(f.agent, private, expected_revision),
        )
        .await
        .unwrap();
}

/// A desk-less admission through the agent's direct binding (see `direct_binding`).
async fn deskless_command(f: &RoleFixture, key: &str) -> PreparedAdmission {
    let mut request = f.admission.request(key, f.admission.manual());
    request.association = RelatedAssociation::Principal(f.principal);
    f.admission.prepare(request).await
}

async fn deskless(f: &RoleFixture, key: &str) -> RunId {
    match f.p().admit(&deskless_command(f, key).await).await.unwrap() {
        AdmissionResult::Created(run) => run,
        other => panic!("a desk-less admission must create a run: {other:?}"),
    }
}

async fn rows(
    f: &RoleFixture,
    run: RunId,
    actor: Option<PrincipalId>,
) -> Vec<run_scopes::ScopeRow> {
    let mut db = f.p().pool().acquire().await.unwrap();
    run_scopes::rows_on(&mut db, f.company(), run, actor)
        .await
        .unwrap()
}

fn unit_write(rows: &[run_scopes::ScopeRow]) -> Option<Uuid> {
    rows.iter()
        .find(|row| row.access == "write" && row.unit_id.is_some())
        .and_then(|row| row.unit_id)
}

/// The target the tool's default save and thread capture both pick, and that a unit save finds
/// none (`memory_write_scope` over the acting agent's frozen rows).
async fn default_target(f: &RoleFixture, run: RunId, agent: Uuid) -> Option<NamespaceOwner> {
    let mut tx = f.p().pool().begin().await.unwrap();
    let eligible = crate::adapters::persistence::workflow::checkpoints::memory_tools::eligible_on(
        &mut tx,
        f.company(),
        run,
        agent,
    )
    .await
    .unwrap();
    memory_write_scope(&eligible, MemorySaveTarget::Default).map(|scope| scope.owner)
}

async fn unsealed(f: &RoleFixture, key: &str) -> RunId {
    super::super::storage_tests::autonomous_agent_storage_tests::native_runs::unsealed_root(
        &f.admission,
        key,
    )
    .await
    .run
}

#[tokio::test]
async fn memory_privacy_admission_clears_only_a_private_agents_deskless_unit_write() {
    let mut f = Box::pin(RoleFixture::new()).await;
    enable(&f).await;
    set(&f, true, 0).await;
    let home = Some(f.department.as_uuid());
    let desk = f.admitted("private-desk").await;
    assert_eq!(
        unit_write(&rows(&f, desk, Some(f.principal)).await),
        home,
        "a desk run of a private agent still writes to the desk's unit"
    );
    direct_binding(&mut f).await;
    let run = deskless(&f, "private-deskless").await;
    let actor = rows(&f, run, Some(f.principal)).await;
    assert_eq!(unit_write(&actor), None, "{:?}", actor.len());
    assert!(
        actor.iter().any(|row| row.unit_id == home && row.own),
        "the home stays readable"
    );
    assert!(
        actor
            .iter()
            .any(|row| row.principal_id == Some(f.principal.as_uuid()) && row.access == "personal"),
        "the agent's personal memory stays writable"
    );
    assert_eq!(
        unit_write(&rows(&f, run, None).await),
        home,
        "the run's base rows keep their write row"
    );
    // A manual run on the agent's direct binding is the person's own private session, so the
    // default falls to their private memory (gate D2 r3); the two-agent test below has none.
    let person = crate::adapters::persistence::memory::person_principal_on(
        &mut f.p().pool().acquire().await.unwrap(),
        f.company().as_uuid(),
        f.admission.binding.target.actor.user_id(),
    )
    .await
    .unwrap();
    assert_eq!(
        default_target(&f, run, f.agent).await,
        Some(NamespaceOwner::Principal(person))
    );
    // A child copies the sealed tuples verbatim (`run_scopes::copy_child_on`), so it keeps this
    // value; `memory_scope_admission_real_child_keeps_historical_report_ids_and_labels_after_rename_or_delete`
    // proves the copy against live changes on a real child.
    set(&f, false, 1).await;
    let cleared = deskless(&f, "shared-deskless").await;
    assert_eq!(
        unit_write(&rows(&f, cleared, Some(f.principal)).await),
        home,
        "cleared again, the next desk-less run writes to the home"
    );
    assert_eq!(
        unit_write(&rows(&f, run, Some(f.principal)).await),
        None,
        "a run admitted while private keeps its frozen value"
    );
}

/// Two acting agents in one desk-less run, one private: only that agent loses its unit write.
/// Production capture over a two-agent manifest on an unsealed run, under the company row.
#[tokio::test]
async fn memory_privacy_admission_two_acting_agents_only_the_private_one_loses_its_unit_write() {
    let f = Box::pin(RoleFixture::new()).await;
    enable(&f).await;
    let (second, second_principal) = super::create_agent(&f.admission.binding, "second").await;
    let second_revision = f.admission.binding.fixture.publish_agent(second).await.id;
    set(&f, true, 0).await;
    let run = unsealed(&f, "two-agents").await;
    let command = f.prepared("two-agents-command").await;
    let manifest = DependencyManifest {
        company_id: f.company(),
        root_run_id: run,
        role_context_department_id: None,
        agents: vec![
            AgentRevisionSelection {
                agent_id: AgentId::new(f.agent),
                revision_id: f.revision,
            },
            AgentRevisionSelection {
                agent_id: AgentId::new(second),
                revision_id: second_revision,
            },
        ],
        workflows: Vec::new(),
        roles: Vec::new(),
    };
    let mut tx = f.p().pool().begin().await.unwrap();
    sqlx::query("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
        .bind(f.company().as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
    let root = crate::adapters::persistence::company::root_on(&mut tx, f.company())
        .await
        .unwrap();
    run_scopes::capture_on(
        &mut tx,
        super::super::agent_manifest::CaptureScope {
            direct_message_target: None,
            company: f.company(),
            actor: f.admission.binding.target.actor,
            binding: command.binding(),
            association: RelatedAssociation::Company,
            scope_root: run,
            room: None,
        },
        &manifest,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(unit_write(&rows(&f, run, Some(f.principal)).await), None);
    assert_eq!(
        unit_write(&rows(&f, run, Some(second_principal)).await),
        Some(root.as_uuid()),
        "the other agent, homed at the root, keeps its unit write"
    );
    assert_eq!(
        default_target(&f, run, f.agent).await,
        Some(NamespaceOwner::Principal(f.principal)),
        "no private session: the private agent's default is its own personal memory"
    );
    assert_eq!(
        default_target(&f, run, second).await,
        Some(NamespaceOwner::Unit(root))
    );
}

async fn waiting(observer: &mut PgConnection, blocker: i32, at_least: i64) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            // A later tuple waiter queues behind the first, so follow the whole wait chain.
            let count: i64 = sqlx::query_scalar(
                "WITH RECURSIVE waiting(pid) AS (\
                    SELECT $1::integer UNION \
                    SELECT activity.pid FROM pg_stat_activity AS activity \
                    JOIN waiting AS blocker ON blocker.pid=ANY(pg_blocking_pids(activity.pid)) \
                    WHERE activity.datname=current_database() AND activity.wait_event_type='Lock'\
                 ) SELECT count(*) FROM waiting WHERE pid<>$1",
            )
            .bind(blocker)
            .fetch_one(&mut *observer)
            .await
            .unwrap();
            if count >= at_least {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the real writers reached the held company lock");
}

/// The setter and a desk-less admission queue on a held company row in the given order; the run
/// freezes the value that committed first, never a mixture.
async fn race(setter_first: bool) {
    let mut f = Box::pin(RoleFixture::new()).await;
    enable(&f).await;
    direct_binding(&mut f).await;
    let command = deskless_command(&f, "privacy-race").await;
    let p = f.p();
    let options = p.pool().connect_options();
    let mut first_observer = PgConnection::connect_with(&options).await.unwrap();
    let mut second_observer = PgConnection::connect_with(&options).await.unwrap();
    let mut gate = p.pool().begin().await.unwrap();
    let blocker: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *gate)
        .await
        .unwrap();
    sqlx::query("SELECT id FROM companies WHERE id=$1 FOR NO KEY UPDATE")
        .bind(f.company().as_uuid())
        .execute(&mut *gate)
        .await
        .unwrap();
    let private = change(f.agent, true, 0);
    let setter = p.set_memory_privacy(f.company(), f.admission.binding.target.actor, &private);
    let admission = p.admit(&command);
    let release = async {
        waiting(&mut second_observer, blocker, 2).await;
        gate.commit().await.unwrap();
    };
    let (set, admitted) = tokio::time::timeout(Duration::from_secs(10), async {
        if setter_first {
            let (set, admitted, ()) = tokio::join!(
                setter,
                async {
                    waiting(&mut first_observer, blocker, 1).await;
                    admission.await
                },
                release
            );
            (set, admitted)
        } else {
            let (admitted, set, ()) = tokio::join!(
                admission,
                async {
                    waiting(&mut first_observer, blocker, 1).await;
                    setter.await
                },
                release
            );
            (set, admitted)
        }
    })
    .await
    .expect("both writers finish, never a deadlock");
    set.unwrap();
    let AdmissionResult::Created(run) = admitted.unwrap() else {
        panic!("the desk-less admission must create a run")
    };
    let expected = if setter_first {
        None
    } else {
        Some(f.department.as_uuid())
    };
    assert_eq!(
        unit_write(&rows(&f, run, Some(f.principal)).await),
        expected,
        "setter first: {setter_first}"
    );
}

#[tokio::test]
async fn memory_privacy_admission_competing_setter_first_freezes_the_private_value() {
    race(true).await;
}

#[tokio::test]
async fn memory_privacy_admission_competing_admission_first_freezes_the_shared_value() {
    race(false).await;
}
