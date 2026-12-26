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

pub(super) fn service(error: ServiceError, message: &'static str) -> AppError {
    if let ServiceError::McpError(err) = &error {
        if err.code.0 == -32021
            || err.message.contains("MissingRequiredClientCapability")
            || err.message.to_ascii_lowercase().contains("elicitation")
        {
            return AppError::McpInteractionRequired;
        }
        if err.code.0 == -32029 || err.message.contains("RESOURCE_EXHAUSTED") {
            return AppError::McpQuotaExceeded;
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
