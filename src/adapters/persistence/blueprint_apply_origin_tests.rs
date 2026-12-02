//! `blueprint_apply_origin_` (plan 10 p05 B1, gate `10B-P05-D1` D1.3 and D1.6): an agent's apply
//! records its run, invocation and proposer, its key does not replay a person's command, and the
//! agent rules refuse it under the lock as the preview would.
use super::blueprint_apply::{count, digest, team};
use super::*;
use crate::adapters::persistence::blueprint_apply::{Hold, HoldLimits, apply_on};
use crate::application::blueprint::operation::RefusalCode;
use crate::application::ports::blueprint::{AgentProposal, ApplyOrigin, ApplyRefusal};

fn proposal(own_unit: DepartmentId, proposer: PrincipalId) -> AgentProposal {
    AgentProposal {
        run: Uuid::new_v4(),
        invocation: Uuid::new_v4(),
        proposer,
        proposer_label: "Builder".into(),
        own_unit,
        selected_agents: Vec::new(),
    }
}

/// Apply `command` on its own department-write transaction and commit what it kept.
async fn applied(
    f: &Departments,
    command: &crate::application::ports::blueprint::ApplyCommand,
) -> Result<crate::application::ports::blueprint::Application, ApplyRefusal> {
    let scope = crate::application::ports::department::DepartmentScope {
        company: command.company,
        actor: command.actor,
    };
    let mut tx = super::begin_department_write(&f.persistence, scope)
        .await
        .unwrap();
    let outcome = apply_on(
        &mut tx,
        f.pool(),
        &provisioning_templates(),
        command,
        Hold::from(std::time::Instant::now(), HoldLimits::SUITE),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    outcome
}

#[tokio::test]
async fn blueprint_apply_origin_an_agents_apply_records_its_run_and_proposer() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let source = "format_version: 1\nunit: {slug: team, charter: Proposed.}\n";
    let plan_digest = digest(&f, f.owner, team, source).await;
    let mut command =
        super::blueprint_hold::command(&f, team, source, plan_digest.clone(), "proposed");
    let proposal = proposal(team, f.member_principal);
    command.origin = ApplyOrigin::Agent(proposal.clone());
    let application = applied(&f, &command).await.unwrap();
    assert!(!application.replayed);
    let row: (
        String,
        Option<Uuid>,
        Option<Uuid>,
        Option<Uuid>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT origin, run_id, invocation_id, proposer_principal_id, proposer_label \
         FROM blueprint_applications WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(application.id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(
        row,
        (
            "agent".to_owned(),
            Some(proposal.run),
            Some(proposal.invocation),
            Some(Uuid::from(proposal.proposer)),
            Some("Builder".to_owned()),
        )
    );
    // The same key replays the same proposal, and is a conflict for a person's command or
    // another run's.
    assert!(applied(&f, &command).await.unwrap().replayed);
    let mut person = command.clone();
    person.origin = ApplyOrigin::Person;
    assert!(matches!(
        applied(&f, &person).await,
        Err(ApplyRefusal::KeyConflict)
    ));
    let mut another_run = command.clone();
    another_run.origin = ApplyOrigin::Agent(AgentProposal {
        run: Uuid::new_v4(),
        ..proposal
    });
    assert!(matches!(
        applied(&f, &another_run).await,
        Err(ApplyRefusal::KeyConflict)
    ));
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM blueprint_applications WHERE company_id = $1"
        )
        .await,
        1
    );
}

/// The agent rules are enforced by the plan the apply makes under the lock (D1.3 r2).
#[tokio::test]
async fn blueprint_apply_origin_a_run_outside_the_target_is_refused_under_the_lock() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (root, team) = team(&f).await;
    let lab = f.create("Lab", Some(root)).await.id;
    let source = "format_version: 1\nunit: {slug: team, charter: Not yours.}\n";
    let plan_digest = digest(&f, f.owner, team, source).await;
    let mut command = super::blueprint_hold::command(&f, team, source, plan_digest, "outside");
    command.origin = ApplyOrigin::Agent(proposal(lab, f.member_principal));
    let refused = applied(&f, &command).await;
    assert!(
        matches!(&refused, Err(ApplyRefusal::Refused(refusals))
            if refusals.list.iter().any(|refusal| refusal.code == RefusalCode::OutsideRunUnit)),
        "{refused:?}"
    );
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM blueprint_applications WHERE company_id = $1"
        )
        .await,
        0
    );
}
