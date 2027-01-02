use super::*;
use crate::adapters::persistence::workflow::tests::{
    approval_test_support::{command, notices},
    message_tests::support::member,
};
use crate::application::workflow::decisions::WorkflowDecisions;

#[path = "harness_token_refusal_tests.rs"]
mod refusal;

#[path = "harness_token_scheduling_tests.rs"]
mod scheduling;

#[path = "harness_token_atomic_tests.rs"]
mod atomic;

#[path = "harness_checkpoint_update_tests.rs"]
mod updates;

#[path = "harness_token_account_order_tests.rs"]
mod account_orders;

struct TokenFixture {
    model: ModelFixture,
    reviewer: WorkflowActor,
}

async fn configured() -> TokenFixture {
    let source: Value =
        serde_json::from_str(&registry::example("context.history").unwrap().source).unwrap();
    configured_source(source).await
}

async fn configured_source(mut source: Value) -> TokenFixture {
    let fixture = Fixture::new().await;
    let reviewer = member(&fixture, "admin").await;
    let reviewer_principal = fixture.principal(reviewer).await;
    source["limits"]["root_budget"] = json!({"activations":10,"model_calls":10,"repetitions":10,
        "tokens":{"max_tokens":150,"reviewers":[{"kind":"principal","id":reviewer_principal}]}});
    let model = open_native(model_support::fixture(fixture, source).await).await;
    TokenFixture {
        model,
        reviewer: WorkflowActor::authenticated(reviewer).unwrap(),
    }
}

#[tokio::test]
async fn workflow_harness_token_approval_never_admits_and_claim_consumes_exact_request() {
    let f = configured().await;
    let model = &f.model;
    let p = model.native.fixture.persistence();
    let notices = notices(p);
    let request = model_request(&reservation());
    let admission = p
        .reserve_workflow_model(model.write, request.clone(), Some(&notices))
        .await
        .unwrap();
    assert!(
        matches!(admission, WorkflowModelAdmission::Parked(_)),
        "{admission:?}"
    );
    assert_eq!(accounting(model).await["calls"], 0);
    assert_eq!(accounting(model).await["rows"], json!([]));
    let paused = stored(&model.native.fixture, model.run.run_id.0).await;
    let command = command(p, model.write.fence.scope, f.reviewer, "approve").await;
    let (left, right) = tokio::join!(
        p.submit_decision(command.clone()),
        p.submit_decision(command.clone())
    );
    left.unwrap();
    right.unwrap();
    assert_eq!(
        stored(&model.native.fixture, model.run.run_id.0).await,
        paused
    );
    assert_eq!(accounting(model).await["calls"], 0);
    p.submit_decision(command).await.unwrap();
    let write = resumed(model, &paused).await;
    let mut tx = p.pool().begin().await.unwrap();
    sqlx::query("UPDATE task_harness_runs SET model_blocked_decision=NULL,revision=revision+1,checkpoint=jsonb_set(checkpoint,'{revision}',to_jsonb(revision+1)) WHERE id=$1")
        .bind(model.run.run_id.0).execute(&mut *tx).await.unwrap();
    assert!(
        tx.commit().await.is_err(),
        "SQL cannot consume approval without its reservation"
    );
    let mut substituted = request.clone();
    substituted.fingerprint = [8; 32];
    assert!(
        p.reserve_workflow_model(write, substituted, Some(&notices))
            .await
            .is_err()
    );
    assert!(matches!(
        p.reserve_workflow_model(write, request.clone(), Some(&notices))
            .await
            .unwrap(),
        WorkflowModelAdmission::New(_)
    ));
    assert_eq!(accounting(model).await["calls"], 1);
    assert!(matches!(
        p.reserve_workflow_model(write, request, Some(&notices))
            .await
            .unwrap(),
        WorkflowModelAdmission::PreviouslyAdmitted(_)
    ));
}

async fn resumed(model: &ModelFixture, paused: &Value) -> WorkflowCheckpointWrite {
    let p = model.native.fixture.persistence();
    let claim = p
        .settled()
        .claim_io(model.write.fence.scope, worker(), model.write.lease_policy)
        .await
        .unwrap()
        .unwrap();
    let write = WorkflowCheckpointWrite {
        fence: claim.fence,
        expected_revision: serde_json::from_value(paused["checkpoint"]["revision"].clone())
            .unwrap(),
        ..model.write
    };
    let WriteOutcome::Applied(run) = p.reserve_workflow_execution(write, 1000).await.unwrap()
    else {
        panic!("execution not reserved")
    };
    WorkflowCheckpointWrite {
        expected_revision: run.revision,
        ..write
    }
}

#[tokio::test]
async fn workflow_harness_token_rejection_preserves_zero_usage_and_cannot_reopen() {
    let f = configured().await;
    let model = &f.model;
    let p = model.native.fixture.persistence();
    let notices = notices(p);
    assert!(matches!(
        p.reserve_workflow_model(model.write, model_request(&reservation()), Some(&notices))
            .await
            .unwrap(),
        WorkflowModelAdmission::Parked(_)
    ));
    let reject = command(p, model.write.fence.scope, f.reviewer, "reject").await;
    p.submit_decision(reject.clone()).await.unwrap();
    assert_eq!(accounting(model).await["rows"], json!([]));
    let state: Value = sqlx::query_scalar("SELECT jsonb_build_object('state',run.state,'refusal',usage.token_refusal) FROM workflow_runs AS run JOIN workflow_run_budgets AS link ON link.company_id=run.company_id AND link.run_id=run.id JOIN workflow_root_budget_usage AS usage ON usage.company_id=link.company_id AND usage.root_run_id=link.root_run_id WHERE run.id=$1")
        .bind(model.write.fence.scope.run.as_uuid()).fetch_one(p.pool()).await.unwrap();
    assert_eq!(state, json!({"state":"failed","refusal":"rejected"}));
    let mut late = reject;
    late.choice = "approve".into();
    assert!(p.submit_decision(late).await.is_err());
    assert!(
        p.settled()
            .claim_io(model.write.fence.scope, worker(), model.write.lease_policy)
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn workflow_harness_token_settlement_records_excess_before_parking() {
    let f = configured().await;
    let model = &f.model;
    let p = model.native.fixture.persistence();
    let notices = notices(p);
    let mut request = reservation();
    request.input_tokens = 50;
    request.output_tokens = 50;
    let WorkflowModelAdmission::New(permit) = p
        .reserve_workflow_model(model.write, model_request(&request), Some(&notices))
        .await
        .unwrap()
    else {
        panic!("admission failed")
    };
    let run = permit.consume();
    let mut turn = response(&request);
    turn.input_tokens = 100;
    turn.output_tokens = 100;
    let write = WorkflowCheckpointWrite {
        expected_revision: run.revision,
        ..model.write
    };
    let WorkflowModelSettlement::Parked { checkpoint, .. } = p
        .settle_workflow_model(write, turn.clone(), Some(&notices))
        .await
        .unwrap()
    else {
        panic!("settlement did not park")
    };
    assert_eq!(checkpoint.turns.last(), Some(&turn));
    let usage = accounting(model).await;
    assert_eq!(usage["calls"], 1);
    assert_eq!(usage["rows"][0]["input_tokens"], 100);
    assert_eq!(usage["rows"][0]["output_tokens"], 100);
    let paused = stored(&model.native.fixture, model.run.run_id.0).await;
    let approve = command(p, model.write.fence.scope, f.reviewer, "approve").await;
    p.submit_decision(approve).await.unwrap();
    let write = resumed(model, &paused).await;
    // The old settled request cannot become a provider-entry permit.
    assert!(matches!(
        p.reserve_workflow_model(write, model_request(&request), Some(&notices))
            .await
            .unwrap(),
        WorkflowModelAdmission::PreviouslyAdmitted(_)
    ));
}

#[tokio::test]
async fn workflow_financial_token_contamination_retains_only_admitted_usage() {
    let f = configured().await;
    let model = &f.model;
    let p = model.native.fixture.persistence();
    let notices = notices(p);
    let mut request = reservation();
    request.input_tokens = 50;
    request.output_tokens = 50;
    let WorkflowModelAdmission::New(permit) = p
        .reserve_workflow_model(model.write, model_request(&request), Some(&notices))
        .await
        .unwrap()
    else {
        panic!("initial owner admits and reserves exact usage");
    };
    let before = accounting(model).await;
    assert_eq!(before["calls"], 1);
    let run = permit.consume();
    let scope = model.write.fence.scope;
    // Simulate contaminated historical metadata while a real owner still holds its request.
    sqlx::query("UPDATE workflow_runs SET params=params||'{\"meta_financial_scope\":null}'::jsonb WHERE (company_id,id)=($1,$2)")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).execute(p.pool()).await.unwrap();
    let mut turn = response(&request);
    turn.input_tokens = 100;
    turn.output_tokens = 100;
    let write = WorkflowCheckpointWrite {
        expected_revision: run.revision,
        ..model.write
    };
    let WorkflowModelSettlement::Refused(saved) = p
        .settle_workflow_model(write, turn.clone(), Some(&notices))
        .await
        .unwrap()
    else {
        panic!("accepted usage must commit as nonprogressing");
    };
    assert_eq!(saved.turns.last(), Some(&turn));
    let settled = accounting(model).await;
    assert_eq!(settled["calls"], 1);
    assert_eq!(settled["rows"][0]["input_tokens"], 100);
    assert_eq!(settled["rows"][0]["output_tokens"], 100);
    assert!(matches!(
        p.settle_workflow_model(write, turn.clone(), Some(&notices))
            .await
            .unwrap(),
        WorkflowModelSettlement::Refused(_)
    ));
    let mut stale = write;
    stale.fence.generation.0 = Uuid::new_v4();
    let WorkflowModelSettlement::Saved(stale_result) = p
        .settle_workflow_model(stale, turn.clone(), Some(&notices))
        .await
        .unwrap()
    else {
        panic!("a foreign generation cannot read this settlement");
    };
    assert!(matches!(*stale_result, WriteOutcome::OwnershipLost));
    let error = sqlx::query("SELECT public.require_workflow_token_progression($1,$2,$3)")
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .bind(scope.execution.as_uuid())
        .execute(p.pool())
        .await
        .unwrap_err();
    assert_eq!(
        error
            .as_database_error()
            .and_then(|error| error.constraint()),
        Some("workflow_guard:require_workflow_token_progression")
    );
    turn.output_tokens += 1;
    assert!(matches!(
        p.settle_workflow_model(write, turn, Some(&notices)).await,
        Err(AppError::Conflict(_))
    ));
    assert_eq!(accounting(model).await, settled);
    let decisions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_decisions WHERE (company_id,run_id)=($1,$2)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(decisions, 0);
}

#[tokio::test]
async fn workflow_harness_token_unavailable_review_replay_cannot_grant_progression() {
    let f = configured().await;
    let model = &f.model;
    let p = model.native.fixture.persistence();
    let notices = notices(p);
    let mut request = reservation();
    request.input_tokens = 50;
    request.output_tokens = 50;
    let WorkflowModelAdmission::New(permit) = p
        .reserve_workflow_model(model.write, model_request(&request), Some(&notices))
        .await
        .unwrap()
    else {
        panic!("admission failed")
    };
    let run = permit.consume();
    let mut turn = response(&request);
    turn.input_tokens = 100;
    turn.output_tokens = 100;
    let write = WorkflowCheckpointWrite {
        expected_revision: run.revision,
        ..model.write
    };
    assert!(matches!(
        p.settle_workflow_model(write, turn.clone(), None)
            .await
            .unwrap(),
        WorkflowModelSettlement::ReviewUnavailable(_)
    ));
    let before = accounting(model).await;
    assert!(matches!(
        p.settle_workflow_model(write, turn, None).await.unwrap(),
        WorkflowModelSettlement::ReviewUnavailable(_)
    ));
    assert_eq!(accounting(model).await, before);
}

mod financial_model_commit {
    use super::*;
use crate::adapters::persistence::workflow::tests::admission_tests::lease_tests::resolution_gate::{
    Abort, Gate, GatePool, HANG_GUARD, Stall, connect, gated_policy, unknown,
};

    impl GatePool for ModelFixture {
        fn gate_pool(&self) -> &sqlx::PgPool {
            self.native.fixture.persistence().pool()
        }
    }

    /// The fixture simulates a held local policy after the production store admitted the
    /// original request. The paired W1 test supplies the separate, real provider-entry proof.
    async fn lose_financial_settlement_ack(commit: bool) {
        let fixture = configured().await;
        let model = &fixture.model;
        let persistence = model.native.fixture.persistence();
        let scope = model.write.fence.scope;
        let mut request = reservation();
        request.input_tokens = 50;
        request.output_tokens = 50;
        let WorkflowModelAdmission::New(permit) = persistence
            .reserve_workflow_model(
                model.write,
                model_request(&request),
                Some(&notices(persistence)),
            )
            .await
            .unwrap()
        else {
            panic!("the original request must be admitted and charged");
        };
        let admitted = permit.consume();
        let write = WorkflowCheckpointWrite {
            expected_revision: admitted.revision,
            lease_policy: gated_policy(),
            ..model.write
        };
        let mut turn = response(&request);
        turn.input_tokens = 100;
        turn.output_tokens = 100;
        sqlx::query("UPDATE workflow_runs SET params=params||'{\"meta_financial_scope\":null}'::jsonb WHERE (company_id,id)=($1,$2)")
        .bind(scope.company.as_uuid()).bind(scope.run.as_uuid())
        .execute(persistence.pool()).await.unwrap();
        let before = accounting(model).await;
        let before_checkpoint = stored(&model.native.fixture, admitted.run_id.0).await;
        assert_eq!(before["calls"], 1);
        assert_eq!(before["rows"].as_array().unwrap().len(), 1);
        assert!(before["rows"][0]["settled_at"].is_null());
        assert_eq!(
            before_checkpoint["model_request_id"],
            json!(request.request_id.0)
        );
        let mut gate = Gate::arm(
            model,
            "model_usage_calls",
            "UPDATE",
            &format!(
                "NEW.request_id='{}' AND OLD.settled_at IS NULL AND NEW.settled_at IS NOT NULL",
                request.request_id.0
            ),
            Stall::Commit,
        )
        .await;
        let (mut observer, _) = connect(model).await;
        let mut unused_reviewer = persistence.pool().begin().await.unwrap();
        sqlx::query("SELECT id FROM users WHERE id=$1 FOR UPDATE")
            .bind(fixture.reviewer.user_id())
            .fetch_one(&mut *unused_reviewer)
            .await
            .unwrap();
        let pending = {
            let persistence = persistence.clone();
            let turn = turn.clone();
            tokio::spawn(async move {
                persistence
                    .settle_workflow_model(write, turn, Some(&notices(&persistence)))
                    .await
            })
        };
        let backend = gate
            .stalled(&mut observer, &[&|| !pending.is_finished()])
            .await;
        let unknown_ack = tokio::time::timeout(HANG_GUARD, pending)
            .await
            .expect("the original attempt must report uncertainty while COMMIT is still held")
            .unwrap()
            .expect_err("the paused COMMIT cannot acknowledge a settled result");
        assert!(unknown(&unknown_ack, "checkpoint.model.settle"));
        let blocked_at_commit: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT FROM pg_stat_activity WHERE pid=$1 AND datname=current_database()
            AND query ILIKE 'commit%' AND wait_event='advisory')",
        )
        .bind(backend)
        .fetch_one(&mut observer)
        .await
        .unwrap();
        assert!(blocked_at_commit);
        assert_eq!(accounting(model).await, before);
        assert_eq!(
            stored(&model.native.fixture, admitted.run_id.0).await,
            before_checkpoint
        );
        gate.abort_on_release(if commit {
            Abort::Nothing
        } else {
            Abort::Backend(backend)
        })
        .await;
        gate.drain().await;

        if commit {
            let settled = accounting(model).await;
            assert_eq!(settled["calls"], 1);
            assert_eq!(settled["rows"].as_array().unwrap().len(), 1);
            assert_eq!(
                settled["rows"][0]["request_id"],
                json!(request.request_id.0)
            );
            assert_eq!(settled["rows"][0]["input_tokens"], 100);
            assert_eq!(settled["rows"][0]["output_tokens"], 100);
            assert!(!settled["rows"][0]["settled_at"].is_null());
            let WorkflowModelSettlement::Refused(saved) = persistence
                .settle_workflow_model(write, turn.clone(), Some(&notices(persistence)))
                .await
                .unwrap()
            else {
                panic!("exact replay must recover committed truth as a nonprogressing refusal");
            };
            assert_eq!(saved.revision.0, admitted.revision.0 + 1);
            assert_eq!(saved.turns.last(), Some(&turn));
            assert_eq!(saved.turns.len(), admitted.turns.len() + 1);
            assert_eq!(accounting(model).await, settled);
        } else {
            assert_eq!(accounting(model).await, before);
            assert_eq!(
                stored(&model.native.fixture, admitted.run_id.0).await,
                before_checkpoint
            );
        }
        let before_retry = accounting(model).await;
        let same = persistence
            .reserve_workflow_model(write, model_request(&request), Some(&notices(persistence)))
            .await;
        assert!(!matches!(same, Ok(WorkflowModelAdmission::New(_))));
        let mut replacement = request.clone();
        replacement.request_id.0 = Uuid::new_v4();
        let replacement = persistence
            .reserve_workflow_model(
                write,
                model_request(&replacement),
                Some(&notices(persistence)),
            )
            .await;
        assert!(!matches!(replacement, Ok(WorkflowModelAdmission::New(_))));
        assert_eq!(accounting(model).await, before_retry);
        let decisions: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM workflow_decisions WHERE (company_id,run_id)=($1,$2)",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .fetch_one(persistence.pool())
        .await
        .unwrap();
        assert_eq!(decisions, 0);
        unused_reviewer.rollback().await.unwrap();
        eprintln!(
            "Observed real settlement COMMIT with lost acknowledgement. Applied={commit}; retained its exact original request with no new provider permit or decision."
        );
    }

    #[tokio::test]
    async fn workflow_financial_model_lost_settlement_ack_recovers_applied_truth() {
        Box::pin(lose_financial_settlement_ack(true)).await;
    }

    #[tokio::test]
    async fn workflow_financial_model_lost_settlement_ack_retains_unconfirmed_after_abort() {
        Box::pin(lose_financial_settlement_ack(false)).await;
    }
}
