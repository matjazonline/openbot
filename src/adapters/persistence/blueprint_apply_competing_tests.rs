//! `blueprint_apply_competing_` (plan 10, 03E; gate `10B-P03-D1` r2.2): competing writers, each
//! with real concurrent transactions, and the apply's own bounds.
use super::blueprint_apply::{apply_as, count, digest, team};
use super::*;
use crate::app_error::AppError;
use crate::application::ports::blueprint::ApplyRefusal;
use crate::application::ports::department::DepartmentRoleAssignment;

#[tokio::test]
async fn blueprint_apply_competing_one_key_twice_makes_one_application_both_callers_see() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let source = "format_version: 1\nunit: {slug: team, charter: Once.}\n";
    let plan_digest = digest(&f, f.owner, team, source).await;
    let (first, second) = tokio::join!(
        apply_as(&f, f.owner, team, source, &plan_digest, "twice"),
        apply_as(&f, f.owner, team, source, &plan_digest, "twice"),
    );
    let (first, second) = (first.unwrap().unwrap(), second.unwrap().unwrap());
    assert_eq!(first.id, second.id);
    assert_eq!(
        u8::from(first.replayed) + u8::from(second.replayed),
        1,
        "one applied, the other replayed it"
    );
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM blueprint_applications WHERE company_id = $1"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn blueprint_apply_competing_two_creates_of_one_slug_commit_once() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let source = "format_version: 1\nunit:\n  slug: team\n  units: [{slug: crew, name: Crew}]\n";
    let plan_digest = digest(&f, f.owner, team, source).await;
    let (first, second) = tokio::join!(
        apply_as(&f, f.owner, team, source, &plan_digest, "one"),
        apply_as(&f, f.owner, team, source, &plan_digest, "two"),
    );
    let outcomes = [first.unwrap(), second.unwrap()];
    let committed = outcomes.iter().filter(|outcome| outcome.is_ok()).count();
    assert_eq!(committed, 1, "{outcomes:?}");
    assert!(
        outcomes.iter().any(|outcome| matches!(
            outcome,
            Err(ApplyRefusal::Stale { .. } | ApplyRefusal::Operation { .. })
        )),
        "{outcomes:?}"
    );
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM departments WHERE company_id = $1 AND slug = 'crew'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM blueprint_applications WHERE company_id = $1"
        )
        .await,
        1
    );
}

/// Long enough that the apply is waiting on the company lock, well under its 1 s bound.
const WAITED: std::time::Duration = std::time::Duration::from_millis(300);

/// A writer that holds the department-write prefix while `hold` runs, tells `held`, keeps the
/// lock for `keep` and commits.
async fn holding<'a, F, Fut>(
    f: &'a Departments,
    actor: Uuid,
    held: &tokio::sync::Notify,
    keep: std::time::Duration,
    hold: F,
) where
    F: FnOnce(sqlx::Transaction<'a, sqlx::Postgres>) -> Fut,
    Fut: std::future::Future<Output = sqlx::Transaction<'a, sqlx::Postgres>>,
{
    let scope = crate::application::ports::department::DepartmentScope {
        company: crate::domain::workflow::CompanyId::new(f.company),
        actor: crate::application::workflow::WorkflowActor::authenticated(actor).unwrap(),
    };
    let tx = super::begin_department_write(&f.persistence, scope)
        .await
        .unwrap();
    let mut tx = hold(tx).await;
    held.notify_one();
    tokio::time::sleep(keep).await;
    sqlx::query("SELECT 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn blueprint_apply_competing_a_role_removed_while_waiting_refuses_the_apply_whole() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    f.use_cases
        .assign_role(
            f.owner,
            f.company,
            team,
            DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: f.member_principal,
                decider: false,
            },
        )
        .await
        .unwrap();
    let source = "format_version: 1\nunit:\n  slug: team\n  skills: [{slug: raced, name: R, description: R., instructions: R.}]\n";
    let plan_digest = digest(&f, f.member, team, source).await;
    let owner = crate::application::workflow::WorkflowActor::authenticated(f.owner).unwrap();
    let company = crate::domain::workflow::CompanyId::new(f.company);
    let member = f.member_principal;
    let held = tokio::sync::Notify::new();
    let ((), applied) = tokio::join!(
        holding(&f, f.owner, &held, WAITED, |mut tx| async move {
            super::clear_department_role_on(
                &mut tx,
                &provisioning_templates(),
                company,
                owner,
                team,
                crate::application::ports::department::DepartmentRoleRemoval {
                    role: DepartmentRole::Lead,
                    principal: member,
                    successor: None,
                },
            )
            .await
            .unwrap();
            tx
        }),
        async {
            held.notified().await;
            apply_as(&f, f.member, team, source, &plan_digest, "raced").await
        },
    );
    // Under the lock the member no longer manages the unit: refused, never half applied.
    assert!(
        matches!(
            &applied,
            Err(AppError::NotFound(_)) | Ok(Err(ApplyRefusal::Operation { .. }))
        ),
        "{applied:?}"
    );
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM skills WHERE company_id = $1 AND slug = 'raced'"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn blueprint_apply_competing_an_archive_racing_the_apply_refuses_the_apply() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let source = "format_version: 1\nunit: {slug: team, charter: Too late.}\n";
    let plan_digest = digest(&f, f.owner, team, source).await;
    let owner = crate::application::workflow::WorkflowActor::authenticated(f.owner).unwrap();
    let scope = crate::application::ports::department::DepartmentScope {
        company: crate::domain::workflow::CompanyId::new(f.company),
        actor: owner,
    };
    let held = tokio::sync::Notify::new();
    let ((), applied) = tokio::join!(
        holding(&f, f.owner, &held, WAITED, |mut tx| async move {
            super::archive_unit_on(
                &mut tx,
                scope,
                team,
                crate::application::ports::department::OpenWork::Refuse,
            )
            .await
            .unwrap();
            tx
        }),
        async {
            held.notified().await;
            apply_as(&f, f.owner, team, source, &plan_digest, "archived").await
        },
    );
    let refused = applied.unwrap();
    assert!(
        matches!(&refused, Err(ApplyRefusal::Refused(refusals)) if refusals.list[0].code
            == crate::application::blueprint::operation::RefusalCode::UnitArchived),
        "{refused:?}"
    );
    let charter: Option<String> =
        sqlx::query_scalar("SELECT charter FROM departments WHERE id = $1")
            .bind(team.as_uuid())
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert_ne!(charter.as_deref(), Some("Too late."));
}

// ---------------------------------------------------------------------------------------------
// The apply's own bounds (gate r2.2).

/// A holder past the waiters' 1 s lock bound: the apply is answered busy and keeps nothing; its
/// retry with the same key applies, and the next one replays it.
#[tokio::test]
async fn blueprint_apply_competing_a_holder_past_the_lock_bound_answers_busy_then_the_retry_applies()
 {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let source = "format_version: 1\nunit: {slug: team, charter: After the wait.}\n";
    let plan_digest = digest(&f, f.owner, team, source).await;
    let held = tokio::sync::Notify::new();
    let past_the_bound = std::time::Duration::from_millis(1_600);
    let ((), busy) = tokio::join!(
        holding(&f, f.owner, &held, past_the_bound, |tx| async move { tx }),
        async {
            held.notified().await;
            apply_as(&f, f.owner, team, source, &plan_digest, "waited").await
        },
    );
    let error = busy.unwrap_err();
    assert!(
        crate::adapters::persistence::company_invite::authority::is_busy(&error),
        "{error:?}"
    );
    let recorded = "SELECT count(*) FROM blueprint_applications WHERE company_id = $1";
    assert_eq!(count(&f, recorded).await, 0);
    let applied = apply_as(&f, f.owner, team, source, &plan_digest, "waited")
        .await
        .unwrap()
        .unwrap();
    assert!(!applied.replayed);
    let replayed = apply_as(&f, f.owner, team, source, &plan_digest, "waited")
        .await
        .unwrap()
        .unwrap();
    assert!(replayed.replayed);
    assert_eq!(replayed.id, applied.id);
    assert_eq!(count(&f, recorded).await, 1);
}

/// Past `APPLY_DEADLINE` the next step is not run: the apply refuses as a whole, the savepoint's
/// writes and its operation id are rolled back, and nothing is recorded.
#[tokio::test]
async fn blueprint_apply_competing_past_the_deadline_refuses_before_the_next_step() {
    use crate::adapters::persistence::blueprint_apply::{
        APPLY_DEADLINE, Hold, HoldLimits, apply_on,
    };
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let source = "format_version: 1\nunit: {slug: team, charter: Too slow.}\n";
    let plan_digest = digest(&f, f.owner, team, source).await;
    let command = super::blueprint_hold::command(&f, team, source, plan_digest, "late");
    let scope = crate::application::ports::department::DepartmentScope {
        company: command.company,
        actor: command.actor,
    };
    let mut tx = super::begin_department_write(&f.persistence, scope)
        .await
        .unwrap();
    let locked_at = std::time::Instant::now()
        .checked_sub(APPLY_DEADLINE + std::time::Duration::from_secs(1))
        .unwrap();
    let outcome = apply_on(
        &mut tx,
        f.pool(),
        &provisioning_templates(),
        &command,
        Hold::from(locked_at, HoldLimits::PRODUCTION),
    )
    .await
    .unwrap();
    assert!(
        matches!(outcome, Err(ApplyRefusal::Deadline)),
        "{outcome:?}"
    );
    let operation: Option<String> =
        sqlx::query_scalar("SELECT current_setting('openbot.administration_operation', true)")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(
        operation.unwrap_or_default(),
        "",
        "reverted with the savepoint"
    );
    // Read on the apply's own transaction, before the caller's rollback.
    let charter: Option<String> =
        sqlx::query_scalar("SELECT charter FROM departments WHERE id = $1")
            .bind(team.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_ne!(charter.as_deref(), Some("Too slow."));
    let recorded: i64 =
        sqlx::query_scalar("SELECT count(*) FROM blueprint_applications WHERE company_id = $1")
            .bind(f.company)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(recorded, 0);
    tx.rollback().await.unwrap();
}
