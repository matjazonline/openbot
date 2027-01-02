use crate::app_error::AppError;
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        // Error messages can contain provider responses, request URLs, or caller text. The
        // request span and response event supply correlation/status; log only a fixed category.
        let error_kind = match &self {
            AppError::WorkflowRole(_) => "workflow_role",
            AppError::KnowledgeTrigger { .. } => "knowledge_trigger",
            AppError::ResourceOutsideUnit(_) => "resource_outside_unit",
            AppError::BudgetExhausted(_) => "budget_exhausted",
            AppError::TriggerRateLimited => "trigger_rate_limited",
            AppError::TriggerConcurrencyLimit => "trigger_concurrency_limit",
            AppError::RunQueueFull => "run_queue_full",
            AppError::UnitArchived => "unit_archived",
            AppError::InteractiveUnsupported => "interactive_unsupported",
            AppError::RoomStepUnsupported => "room_step_unsupported",
            AppError::UnitArchiveOpenWork { .. } => "unit_archive_open_work",
            AppError::KnowledgeRelease { .. } => "knowledge_release",
            AppError::RequestAboveLevel { .. } => "request_above_level",
            AppError::Execution(_) => "execution",
            AppError::Database(_) => "database",
            AppError::DatabaseTimeout(_) => "database_timeout",
            AppError::WorkflowGuard(_) => "workflow_guard",
            AppError::InvalidCredentials => "invalid_credentials",
            AppError::McpAuthentication => "mcp_authentication",
            AppError::McpInteractionRequired => "mcp_interaction_required",
            AppError::McpQuotaExceeded => "mcp_quota_exceeded",
            AppError::McpPreparationDeferred(_) => "mcp_preparation_deferred",
            AppError::ProtectedAuthorityDeferred(_) => "protected_authority_deferred",
            AppError::ServiceUnavailable(_) => "service_unavailable",
            AppError::BadRequest(_) => "bad_request",
            AppError::NativeMcpNotAdmitted => "native_mcp_not_admitted",
            AppError::NotFound(_) => "not_found",
            AppError::Forbidden(_) => "forbidden",
            AppError::Conflict(_) => "conflict",
            AppError::Superseded(_) => "superseded",
            AppError::Timeout(_) => "timeout",
            AppError::Internal(_) => "internal",
        };
        tracing::error!(error_kind, "Request failed");

        let knowledge_code = self.knowledge_code();
        match self {
            AppError::WorkflowRole(refusal) => (
                StatusCode::BAD_REQUEST,
                axum::Json(serde_json::json!({"code":refusal.kind.code(),"error":refusal.to_string(),"step":refusal.step,"role":refusal.role})),
            ).into_response(),
            AppError::BudgetExhausted(refusal) => (
                StatusCode::BAD_REQUEST,
                axum::Json(serde_json::json!({"code":refusal.code(),"error":refusal.to_string(),
                    "unit":refusal.unit,"period":refusal.period})),
            ).into_response(),
            AppError::TriggerRateLimited => (
                StatusCode::TOO_MANY_REQUESTS,
                axum::Json(serde_json::json!({"code":"rate_limited","error":AppError::TriggerRateLimited.to_string()})),
            ).into_response(),
            AppError::TriggerConcurrencyLimit => (
                StatusCode::TOO_MANY_REQUESTS,
                axum::Json(serde_json::json!({"code":"budget_exceeded","error":AppError::TriggerConcurrencyLimit.to_string()})),
            ).into_response(),
            AppError::RunQueueFull => (
                StatusCode::TOO_MANY_REQUESTS,
                axum::Json(serde_json::json!({"code":AppError::RUN_QUEUE_FULL,
                    "error":AppError::RunQueueFull.to_string()})),
            ).into_response(),
            AppError::UnitArchived => (
                StatusCode::CONFLICT,
                axum::Json(serde_json::json!({"code":AppError::UNIT_ARCHIVED,
                    "error":AppError::UnitArchived.to_string()})),
            ).into_response(),
            AppError::RoomStepUnsupported => (
                StatusCode::BAD_REQUEST,
                axum::Json(serde_json::json!({"code":AppError::ROOM_STEP_UNSUPPORTED,
                    "error":AppError::RoomStepUnsupported.to_string()})),
            ).into_response(),
            AppError::InteractiveUnsupported => (
                StatusCode::BAD_REQUEST,
                axum::Json(serde_json::json!({
                    "code":crate::application::workflow::channel_call::INTERACTIVE_UNSUPPORTED,
                    "error":AppError::InteractiveUnsupported.to_string()})),
            ).into_response(),
            AppError::UnitArchiveOpenWork { count, elsewhere, cancellable } => (
                StatusCode::CONFLICT,
                axum::Json(serde_json::json!({"code":AppError::UNIT_ARCHIVE_OPEN_WORK,
                    "error":AppError::UnitArchiveOpenWork { count, elsewhere, cancellable }.to_string(),
                    "count":count,"elsewhere":elsewhere,"cancellable":cancellable})),
            ).into_response(),
            AppError::ResourceOutsideUnit(refusal) => (
                StatusCode::BAD_REQUEST,
                axum::Json(serde_json::json!({"code":refusal.code(),"error":refusal.to_string(),
                    "kind":refusal.kind.code(),"resource":refusal.resource,"name":refusal.name})),
            ).into_response(),
            AppError::KnowledgeTrigger { .. } => (
                StatusCode::BAD_REQUEST,
                axum::Json(serde_json::json!({"code":knowledge_code,"error":"The triggering message exceeds this audience's access level"})),
            ).into_response(),
            AppError::KnowledgeRelease { .. } => (
                StatusCode::FORBIDDEN,
                axum::Json(serde_json::json!({"code":knowledge_code,"error":"The destination cannot receive this run's content"})),
            ).into_response(),
            AppError::RequestAboveLevel { content, limit } => (
                StatusCode::FORBIDDEN,
                axum::Json(serde_json::json!({
                    "code": knowledge_code,
                    "error": format!(
                        "This run has read content at level {}; the destination accepts this request up to level {}",
                        content.as_i16(),
                        limit.as_i16()
                    ),
                })),
            ).into_response(),
            AppError::Execution(_) => {
                (StatusCode::UNPROCESSABLE_ENTITY, "Execution stopped").into_response()
            }
            AppError::Database(_) | AppError::WorkflowGuard(_) => {
                (StatusCode::INTERNAL_SERVER_ERROR, "Database error").into_response()
            }
            AppError::DatabaseTimeout(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "The database is busy. Try again shortly.",
            )
                .into_response(),
            AppError::InvalidCredentials => {
                (StatusCode::UNAUTHORIZED, "Invalid credentials").into_response()
            }
            AppError::McpAuthentication => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "MCP service rejected the configured credentials",
            )
                .into_response(),
            AppError::McpInteractionRequired => (
                StatusCode::CONFLICT,
                "MCP service requires interactive user confirmation",
            )
                .into_response(),
            AppError::McpQuotaExceeded => (
                StatusCode::TOO_MANY_REQUESTS,
                "MCP service quota exceeded",
            )
                .into_response(),
            AppError::McpPreparationDeferred(at) => {
                let retry = (at - chrono::Utc::now()).num_seconds().saturating_add(1).max(1);
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    [("retry-after", retry.to_string())],
                    "MCP capacity is temporarily unavailable",
                ).into_response()
            }
            AppError::ProtectedAuthorityDeferred(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Workflow authority is temporarily unavailable",
            )
                .into_response(),
            AppError::ServiceUnavailable(_) => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Service is busy. Try again shortly.",
            )
                .into_response(),
            AppError::BadRequest(message) => (StatusCode::BAD_REQUEST, message).into_response(),
            AppError::NativeMcpNotAdmitted => (
                StatusCode::BAD_REQUEST,
                [("x-openbot-mcp-not-admitted", "invalid_arguments"), ("cache-control", "private, no-store")],
                "Native MCP arguments failed pre-admission validation",
            ).into_response(),
            AppError::NotFound(message) => (StatusCode::NOT_FOUND, message).into_response(),
            AppError::Forbidden(message) => (StatusCode::FORBIDDEN, message).into_response(),
            AppError::Conflict(message) | AppError::Superseded(message) => {
                (StatusCode::CONFLICT, message).into_response()
            }
            AppError::Timeout(_) => {
                (StatusCode::INTERNAL_SERVER_ERROR, "Execution timed out").into_response()
            }
            AppError::Internal(_) => {
                (StatusCode::INTERNAL_SERVER_ERROR, "Internal error").into_response()
            }
        }
    }
}

#[cfg(test)]
mod role_tests {
    use super::*;
    use crate::domain::workflow::StepId;
    use crate::entities::department::{DepartmentRole, RoleAdmissionRefusal, RoleRefusalKind};

    #[tokio::test]
    async fn workflow_role_http_refusal_is_a_bounded_named_bad_request() {
        let refusal = RoleAdmissionRefusal::new(
            StepId::parse("draft").unwrap(),
            DepartmentRole::Lead,
            RoleRefusalKind::NoHolder,
        );
        let response = AppError::WorkflowRole(refusal).into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["code"], "workflow.role_no_holder");
        assert_eq!(value["step"], "draft");
        assert_eq!(value["role"], "lead");
        assert_eq!(value.as_object().unwrap().len(), 4);
        assert!(value["error"].as_str().unwrap().contains("draft"));
    }

    /// Plan07 02B (07UR-P02-B2-F2): a cap refusal is a 400 naming the code, unit and period.
    #[tokio::test]
    async fn unit_budget_http_refusal_is_a_bounded_named_bad_request() {
        let unit = uuid::Uuid::new_v4();
        let response = AppError::BudgetExhausted(crate::app_error::BudgetExhausted {
            unit,
            name: "Sales".into(),
            period: "month",
        })
        .into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        let bytes = axum::body::to_bytes(response.into_body(), 1024)
            .await
            .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["code"], "budget.unit_exhausted");
        assert_eq!(value["unit"], unit.to_string());
        assert_eq!(value["period"], "month");
        assert_eq!(value.as_object().unwrap().len(), 4);
        assert!(value["error"].as_str().unwrap().contains("Sales"));
    }
}
