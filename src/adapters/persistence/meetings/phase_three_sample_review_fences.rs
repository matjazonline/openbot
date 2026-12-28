use super::*;

#[tokio::test]
async fn meeting_workflow_handoff_literal_run_deadline_and_late_approval() {
    Box::pin(run_literal(
        CrmScenario::ReviewDeadline,
        false,
        false,
        false,
        false,
    ))
    .await;
}

#[tokio::test]
async fn meeting_workflow_handoff_literal_revokes_current_authority_at_each_release_boundary() {
    for case in [
        CrmScenario::TriggerReplacedBeforeStart,
        CrmScenario::ActivationChangedAtReview,
        CrmScenario::ConfigurationChangedAfterQueue,
        CrmScenario::DeletedAtReview,
        CrmScenario::DeletedAfterQueue,
    ] {
        Box::pin(run_literal(case, false, false, false, false)).await;
    }
}

pub(super) async fn replace_trigger(
    f: &Fixture,
    engine: &WorkflowEngine,
    binding: WorkflowBindingId,
) {
    let actor = WorkflowActor::authenticated(f.owner).unwrap();
    assert_eq!(
        engine
            .services()
            .set_meeting_trigger(f.company, actor, binding, 1, false)
            .await
            .unwrap(),
        (2, false)
    );
    assert_eq!(
        engine
            .services()
            .set_meeting_trigger(f.company, actor, binding, 2, true)
            .await
            .unwrap(),
        (3, true)
    );
}

pub(super) async fn current_binding_revision(
    f: &Fixture,
    binding: WorkflowBindingId,
) -> crate::domain::workflow::BindingStateRevision {
    let revision: i64 = sqlx::query_scalar(
        "SELECT state_revision FROM workflow_bindings WHERE (company_id,id)=($1,$2)",
    )
    .bind(f.company.as_uuid())
    .bind(binding.as_uuid())
    .fetch_one(f.pool())
    .await
    .unwrap();
    crate::domain::workflow::BindingStateRevision::new(revision.try_into().unwrap()).unwrap()
}

pub(super) async fn assert_retired(f: &Fixture, event: &str, state: &str) {
    loop {
        let retired: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM workflow_runs AS run JOIN workflow_run_events AS event
              ON (event.company_id,event.run_id)=(run.company_id,run.id)
              WHERE run.company_id=$1 AND event.event_kind=$2 AND run.state=$3)",
        )
        .bind(f.company.as_uuid())
        .bind(event)
        .bind(state)
        .fetch_one(f.pool())
        .await
        .unwrap();
        if retired {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}
