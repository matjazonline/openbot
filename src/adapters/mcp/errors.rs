//! Inspect only typed transport failures. Raw remote protocol errors never become diagnostics.
use super::{failed, http};
use crate::app_error::AppError;
use rmcp::{service::ServiceError, transport::DynamicTransportError};

fn authentication(error: &DynamicTransportError) -> bool {
    matches!(
        error.error.downcast_ref::<http::Error>(),
        Some(http::Error::Client(http::HttpFailure::Authentication))
    )
}

fn quota(error: &DynamicTransportError) -> bool {
    matches!(
        error.error.downcast_ref::<http::Error>(),
        Some(http::Error::Client(http::HttpFailure::Quota))
    )
}

pub(super) fn initialization(error: rmcp::service::ClientInitializeError) -> AppError {
    if let rmcp::service::ClientInitializeError::TransportError { error, .. } = &error {
        if authentication(error) {
            return AppError::McpAuthentication;
        }
        if quota(error) {
            return AppError::McpQuotaExceeded;
        }
    }
    failed("MCP initialization failed")
}

pub(super) fn service(error: ServiceError, message: &'static str, endpoint: &str) -> AppError {
    // Only the pinned Sheets endpoint has a receipt policy for these protocol codes.
    // Free-form messages cannot establish that a write was rejected before execution.
    // https://developers.google.com/workspace/guides/mcp-elicitation
    if endpoint == crate::application::integrations::manifests::SHEETS_MCP_ENDPOINT
        && let ServiceError::McpError(err) = &error
    {
        match err.code.0 {
            -32021 => return AppError::McpInteractionRequired,
            -32029 => return AppError::McpQuotaExceeded,
            _ => {}
        }
    }
    if let ServiceError::TransportSend(error) = &error {
        if authentication(error) {
            return AppError::McpAuthentication;
        }
        if quota(error) {
            return AppError::McpQuotaExceeded;
        }
        if matches!(
            error.error.downcast_ref::<http::Error>(),
            Some(http::Error::Client(http::HttpFailure::Screening))
        ) {
            return super::screening_blocked();
        }
    }
    failed(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::integrations::manifests::{GMAIL_MCP_ENDPOINT, SHEETS_MCP_ENDPOINT};

    #[test]
    fn sheets_rejections_require_exact_endpoint_and_protocol_code() {
        let classify = |endpoint, code: i32| {
            let error = serde_json::from_value(serde_json::json!({
                "code": code, "message": "provider failure"
            }))
            .unwrap();
            service(ServiceError::McpError(error), "unknown outcome", endpoint)
        };
        assert!(matches!(
            classify(SHEETS_MCP_ENDPOINT, -32021),
            AppError::McpInteractionRequired
        ));
        assert!(matches!(
            classify(SHEETS_MCP_ENDPOINT, -32029),
            AppError::McpQuotaExceeded
        ));
        for code in [-32021, -32029] {
            assert!(matches!(
                classify(GMAIL_MCP_ENDPOINT, code),
                AppError::BadRequest(_)
            ));
        }
    }
}
