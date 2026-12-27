use super::jev_tests::{admit, bound_source, create, fixture};
use super::*;
use crate::adapters::{http::pages, protocols::email::EmailRenderer, workflow_jev::tests::server};
use crate::application::{
    transport::{DeliveryComposer, TransportRenderers},
    workflow::{
        decisions::*, lease::*, polling::*, reads::WorkflowReads, run_views::RunViews, worker::*,
    },
};
use crate::infra::workflow::WorkflowEngine;
use serde_json::{Value, json};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

fn notices(f: &Fixture) -> DecisionNotices {
    let renderers = Arc::new(
        TransportRenderers::new()
            .register(Arc::new(EmailRenderer::new("agents.test")))
            .unwrap(),
    );
    DecisionNotices::new(
        DeliveryComposer::new(renderers, Arc::new(f.persistence.clone())),
        "https://agents.test",
        "agents.test",
    )
}

async fn drive(f: &Fixture, engine: &WorkflowEngine, run: RunId) {
    let notices = notices(f);
    let worker = WorkflowWorker {
        port: &f.persistence,
        handler: engine.handler(),
        notices: Some(&notices),
        worker: WorkflowWorkerId(Uuid::new_v4()),
        lease: LeasePolicy::new(Duration::from_secs(30)).unwrap(),
        poll: PollPolicy::new(Duration::from_secs(1), 16).unwrap(),
        active_jobs: None,
        monitoring: None,
    };
    for _ in 0..8 {
        let candidates = f.persistence.poll_work(None, 16).await.unwrap();
        let Some(candidate) = candidates
            .candidates
            .into_iter()
            .find(|candidate| candidate.scope.run == run)
        else {
            return;
        };
        worker
            .process(candidate, &CancellationToken::new())
            .await
            .unwrap();
    }
    panic!("scenario did not quiesce");
}

async fn assert_history(f: &Fixture, run: RunId, step_name: &str, output: &Value) {
    let detail = f
        .persistence
        .run_detail(f.target.company, run)
        .await
        .unwrap()
        .unwrap();
    let execution = detail
        .executions
        .iter()
        .find(|step| step.step == step_name)
        .unwrap()
        .execution;
    let view = f
        .persistence
        .step_view(
            crate::application::workflow::run_views::RunReadScope {
                company: f.target.company,
                run,
                viewer: f.target.actor,
            },
            execution,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(view.committed_output.as_ref().unwrap(), output);
    assert_eq!(view.model_calls.len(), 1);
    assert_eq!(view.model_calls[0].provider, "typesafe");
    let html = pages::run_step_body(&pages::StepBodyView {
        company_id: f.target.company.as_uuid(),
        run: Uuid::new_v4(),
        calls: &Default::default(),
        step: &view,
    });
    assert!(html.contains("typesafe") && html.contains("jev-1.14.0"));
    assert!(
        !html.contains("fixture-jev-secret")
            && !html.contains("data_base64")
            && !html.contains("enc:v2")
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM model_usage_calls WHERE run_id=$1 AND agent_id IS NULL AND provider='typesafe' AND settled_at IS NOT NULL")
        .bind(run.as_uuid()).fetch_one(f.persistence.pool()).await.unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn jev_end_to_end_mixed_thresholds_automatic_and_uncertain_human() {
    for (sample, choice, change_urgency) in [
        ("sample", None, false),
        ("uncertain_sample", Some("accept"), false),
        ("sample", Some("accept"), true),
        ("sample", Some("reject"), true),
    ] {
        let human = choice.is_some();
        let f = fixture().await;
        let c = create(&f).await;
        let fixture: Value =
            serde_json::from_str(include_str!("../../../../samples/jev-triage.json")).unwrap();
        let mut source = fixture["source"].clone();
        source["steps"]["review"]["with"]["reviewers"]["literal"][0]["id"] =
            json!(f.principal(f.target.actor.user_id()).await);
        let target = bound_source(&f, &c, source).await;
        let AdmissionResult::Created(run) = admit(&f, target, "mixed-scenario").await.unwrap()
        else {
            panic!()
        };
        let mut output = fixture[sample]["scripts"][0]["responses"][0]["output"].clone();
        if change_urgency {
            output["answers"]["urgent"]["noul"] = json!(0.90);
        }
        let (http, server) = server(
            200,
            "",
            serde_json::to_vec(&output).unwrap(),
            Duration::ZERO,
        )
        .await;
        let engine =
            WorkflowEngine::for_tests(f.persistence.clone()).with_jev_test_provider(Arc::new(http));
        drive(&f, &engine, run).await;
        server.await.unwrap();
        assert_history(&f, run, "evaluate", &output).await;
        let detail = f
            .persistence
            .run_detail(target.company, run)
            .await
            .unwrap()
            .unwrap();
        let before = triage_pane(&f, run).await;
        assert!(before.contains(r#"data-workflow-view="run""#));
        assert_run_route(
            &before,
            if human { "uncertain" } else { "automatic" },
            "traversed",
        );
        assert_run_route(
            &before,
            if human { "automatic" } else { "uncertain" },
            "bypassed",
        );
        if let Some(choice) = choice {
            assert_eq!(detail.summary.state, "waiting");
            assert!(before.contains("decision needed"));
            assert_run_route(&before, "accept", "pending");
            assert_run_route(&before, "reject", "pending");
            let decision = DecisionId(detail.waits.iter().find_map(|wait| wait.decision).unwrap());
            if change_urgency {
                observe_workflow_browser(
                    &f,
                    run,
                    "WORKFLOW_TRIAGE_BROWSER_PROBE",
                    &format!("{choice}-waiting"),
                )
                .await;
            }
            let view = f
                .persistence
                .read_decision(target.company, target.actor, decision)
                .await
                .unwrap();
            let feedback = if choice == "reject" {
                "Reopen billing investigation"
            } else {
                ""
            };
            f.persistence
                .submit_decision(SubmitDecision {
                    company: target.company,
                    actor: target.actor,
                    decision,
                    command_key: DecisionCommandKey::parse(choice).unwrap(),
                    expected_revision: view.revision,
                    expected_artifact: view.artifact_digest,
                    choice: choice.into(),
                    feedback: feedback.into(),
                    data: json!({"path":"human"}),
                    teach: None,
                })
                .await
                .unwrap();
            drive(&f, &engine, run).await;
            let resolved = triage_pane(&f, run).await;
            assert_run_route(&resolved, choice, "traversed");
            assert_run_route(
                &resolved,
                if choice == "accept" {
                    "reject"
                } else {
                    "accept"
                },
                "bypassed",
            );
            let body = crate::adapters::http::routes::workflows::run_page_for_tests(
                &f.persistence,
                target.actor.user_id(),
                target.company.as_uuid(),
                run.as_uuid(),
                Some(
                    detail
                        .waits
                        .iter()
                        .find(|wait| wait.decision.is_some())
                        .unwrap()
                        .execution,
                ),
            )
            .await
            .unwrap();
            if choice == "reject" {
                assert!(body.contains(feedback), "{body}");
            }
            if change_urgency {
                observe_workflow_browser(&f, run, "WORKFLOW_TRIAGE_BROWSER_PROBE", choice).await;
            }
        } else {
            assert!(
                detail
                    .executions
                    .iter()
                    .any(|step| step.step == "automatic")
            );
            assert!(!detail.executions.iter().any(|step| step.step == "review"));
            observe_workflow_browser(&f, run, "WORKFLOW_TRIAGE_BROWSER_PROBE", "automatic").await;
        }
        assert_eq!(
            f.persistence
                .run_detail(target.company, run)
                .await
                .unwrap()
                .unwrap()
                .summary
                .state,
            "succeeded"
        );
    }
}

/// An opt-in probe can open this fixture in a production browser before its owned database
/// is dropped. It receives the database name, company, run and scenario as separate arguments.
pub(super) async fn observe_workflow_browser(
    f: &Fixture,
    run: RunId,
    probe_env: &str,
    scenario: &str,
) {
    use crate::application::use_cases::user::{UserCredentialsHasher, UserPersistence};
    let Some(probe) = std::env::var_os(probe_env) else {
        return;
    };
    let password = "Triage-browser-fixture-287!";
    let hash = crate::infra::argon2_password_hasher()
        .hash_password(password)
        .unwrap();
    f.persistence
        .update_password_hash(f.target.actor.user_id(), &hash)
        .await
        .unwrap();
    let options = f.persistence.pool().connect_options();
    let database = options.get_database().unwrap();
    assert!(database.starts_with("open_bots_own_"));
    let status = tokio::process::Command::new(probe)
        .arg(database)
        .arg(f.target.company.as_uuid().to_string())
        .arg(run.as_uuid().to_string())
        .arg(scenario)
        .env("WORKFLOW_TRIAGE_BROWSER_PASSWORD", password)
        .kill_on_drop(true)
        .status()
        .await
        .unwrap();
    assert!(
        status.success(),
        "workflow browser probe failed: {scenario}"
    );
}

async fn triage_pane(f: &Fixture, run: RunId) -> String {
    crate::adapters::http::routes::workflows::run_page_for_tests(
        &f.persistence,
        f.target.actor.user_id(),
        f.target.company.as_uuid(),
        run.as_uuid(),
        None,
    )
    .await
    .unwrap()
}

fn assert_run_route(html: &str, choice: &str, mark: &str) {
    let edge =
        format!(r#"<li data-workflow-route="{mark}"><span class="font-mono">{choice}</span>"#);
    assert!(html.contains(&edge), "{edge} in {html}");
}

#[tokio::test]
async fn jev_end_to_end_box_worker_history_and_invalid_output_rejection() {
    use crate::adapters::{
        storage::{BucketKind, FileStorage, test_support::FakeStorage},
        workflow_jev::JevAssetReader,
    };
    use crate::application::workflow::jev::assets::tests as images;
    for invalid in [false, true] {
        let f = fixture().await;
        let c = create(&f).await;
        let bytes = images::png(280, 280);
        let attachment = super::jev_assets_tests::attachment(&f, &bytes).await;
        let storage = Arc::new(FakeStorage::new());
        storage
            .store_object(BucketKind::Private, &attachment.key, "image/png", bytes)
            .await
            .unwrap();
        let fixture: Value =
            serde_json::from_str(include_str!("../../../../samples/jev-image.json")).unwrap();
        let mut source = fixture["source"].clone();
        source["steps"]["start"]["with"]["assets"]["literal"]["photo"] = attachment.reference;
        let target = bound_source(&f, &c, source).await;
        let AdmissionResult::Created(run) = admit(&f, target, "box-scenario").await.unwrap() else {
            panic!()
        };
        let mut output = images::output();
        if invalid {
            output["answers"]["mug"]["box"]["right"] = json!(0.01);
        }
        let (http, server) = server(
            200,
            "",
            serde_json::to_vec(&output).unwrap(),
            Duration::ZERO,
        )
        .await;
        let engine = WorkflowEngine::for_tests(f.persistence.clone())
            .with_jev_test_provider(Arc::new(http))
            .with_jev_assets(Arc::new(JevAssetReader::new(
                f.persistence.clone(),
                Some(storage),
            )));
        drive(&f, &engine, run).await;
        let wire = server.await.unwrap();
        assert!(wire.contains("data_base64"));
        let detail = f
            .persistence
            .run_detail(target.company, run)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            detail.summary.state,
            if invalid { "failed" } else { "succeeded" }
        );
        if !invalid {
            assert_history(&f, run, "start", &output).await;
        }
        let ledger: String = sqlx::query_scalar("SELECT to_jsonb(invocation)::text FROM workflow_jev_invocations AS invocation WHERE run_id=$1").bind(run.as_uuid()).fetch_one(f.persistence.pool()).await.unwrap();
        assert!(!ledger.contains("data_base64") && !ledger.contains("fixture-jev-secret"));
    }
}
