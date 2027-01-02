use super::super::{
    meta_financial_http::Purpose, meta_r49_observation as trace, meta_r51_observation as paid,
};
use super::*;
use crate::{
    adapters::http::routes::workflows::{reconciliation_test_router, step_view_test_request},
    application::{
        session::{SessionId, VerifiedSession},
        workflow::run_views::RunReadScope,
    },
    infra::workflow::WorkflowServices,
};
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
    response::Response,
};
use std::path::Path;
use tower::ServiceExt;

const TEMPORARY_CAPACITY: &[u8] = b"MCP capacity is temporarily unavailable";

pub(super) async fn verify(
    p: &PostgresPersistence,
    engine: Arc<WorkflowServices>,
    directory: &Path,
    company: CompanyId,
    run: RunId,
    viewer: WorkflowActor,
) -> (RunReadScope, Uuid) {
    let scope = RunReadScope {
        company,
        run,
        viewer,
    };
    let router = reconciliation_test_router(engine.clone());
    let run_path = format!(
        "/api/companies/{}/workflow-runs/{}",
        company.as_uuid(),
        run.as_uuid()
    );
    let invocation = begin(scope, Purpose::VisibilityBefore);
    let response = trace::invoke(invocation, get(&router, scope, &run_path, invocation)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), 512 * 1024).await.unwrap();
    let result: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(result["run_id"], json!(run.as_uuid()));
    assert_eq!(result["payload_restricted"], false);
    let executions = result["executions"].as_array().unwrap();
    let file = executions.iter().find(|row| row["step"] == "file").unwrap();
    assert!(
        result["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|action| action["execution_id"] == file["execution_id"]),
        "the exact authorized Run includes its native FILE action"
    );
    let mut models = executions.iter().filter(|row| row["step"] == "model");
    let model: Uuid =
        serde_json::from_value(models.next().unwrap()["execution_id"].clone()).unwrap();
    assert!(models.next().is_none());
    finish(
        directory,
        scope,
        model,
        Purpose::VisibilityBefore,
        invocation,
    );

    let invocation = begin(scope, Purpose::StepBefore);
    let step = trace::invoke(
        invocation,
        a3_wait_financial_permit(|| async {
            let result = step_view_test_request(engine.clone(), scope, model).await;
            if matches!(result, Err(AppError::McpPreparationDeferred(_))) {
                paid::assert_named_view_unentered(invocation);
            }
            result
        }),
    )
    .await
    .unwrap()
    .expect("authorized exact model step");
    assert_eq!(step.execution, model);
    assert_eq!(step.step, "model");
    assert!(!step.payload_restricted);
    finish(directory, scope, model, Purpose::StepBefore, invocation);

    assert_empty_history(p, scope, model).await;
    let invocation = begin(scope, Purpose::HistoryBefore);
    let history_path = format!("{run_path}/steps/{model}/history");
    let response = trace::invoke(invocation, get(&router, scope, &history_path, invocation)).await;
    assert_empty_response(response).await;
    finish(directory, scope, model, Purpose::HistoryBefore, invocation);

    a3_financial_view_boundaries(p, scope, model).await;
    (scope, model)
}

fn begin(scope: RunReadScope, purpose: Purpose) -> Uuid {
    let invocation = Uuid::new_v4();
    paid::begin_named_view(
        scope.run.as_uuid(),
        scope.viewer.user_id(),
        purpose,
        invocation,
    );
    invocation
}

fn finish(
    directory: &Path,
    scope: RunReadScope,
    execution: Uuid,
    purpose: Purpose,
    invocation: Uuid,
) {
    a3_peer_json(
        directory,
        &format!("r53-reserved-view-{purpose:?}.json"),
        &json!({
            "company": scope.company.as_uuid(),
            "run": scope.run.as_uuid(),
            "viewer": scope.viewer.user_id(),
            "execution": execution,
            "purpose": purpose,
            "invocation": invocation,
        }),
    );
    paid::finish_named_view(purpose, invocation);
}

pub(super) async fn assert_empty_history(
    p: &PostgresPersistence,
    scope: RunReadScope,
    execution: Uuid,
) {
    let exchanges: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM agent_history_exchanges WHERE (company_id,run_id,execution_id)=($1,$2,$3)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(execution)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        exchanges, 0,
        "protected model work cannot publish a general exchange"
    );
}

pub(super) async fn assert_empty_response(response: Response) {
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        to_bytes(response.into_body(), 1024).await.unwrap().as_ref(),
        b"Agent history"
    );
}

async fn get(router: &axum::Router, scope: RunReadScope, path: &str, invocation: Uuid) -> Response {
    let session = VerifiedSession {
        user_id: scope.viewer.user_id(),
        session_id: SessionId(Uuid::new_v4()),
    };
    a3_receive_by(
        tokio::time::Instant::now() + Duration::from_secs(75),
        async {
            loop {
                let response = get_once(router, session, path).await;
                if response.status() != StatusCode::TOO_MANY_REQUESTS {
                    return response;
                }
                paid::assert_named_view_unentered(invocation);
                tokio::time::sleep(capacity_delay(response).await).await;
            }
        },
    )
    .await
    .expect("reserved saved view must complete under its original 75-second limit")
}

pub(super) async fn get_once(
    router: &axum::Router,
    session: VerifiedSession,
    path: &str,
) -> Response {
    let mut request = Request::builder()
        .method(axum::http::Method::GET)
        .uri(path)
        .body(Body::empty())
        .unwrap();
    request.extensions_mut().insert(session);
    router.clone().oneshot(request).await.unwrap()
}

pub(super) async fn capacity_delay(response: Response) -> Duration {
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let retry = response
        .headers()
        .get(header::RETRY_AFTER)
        .unwrap()
        .to_str()
        .unwrap();
    let seconds: u64 = retry.parse().unwrap();
    assert!(seconds > 0);
    assert_eq!(
        to_bytes(response.into_body(), 1024).await.unwrap().as_ref(),
        TEMPORARY_CAPACITY
    );
    Duration::from_secs(seconds)
}
