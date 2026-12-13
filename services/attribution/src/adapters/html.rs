pub(crate) fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Only this escaped HTML constructor can mint the marker. The HTTP boundary
/// still replaces arbitrary non-JSON failures with its redacted problem body.
#[derive(Clone)]
pub(crate) struct SafeError(());
pub(crate) fn error(
    status: axum::http::StatusCode,
    title: &str,
    message: &str,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let mut response=(status,axum::response::Html(format!("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><title>{}</title></head><body><main><h1>{}</h1><p role=\"alert\">{}</p><a href=\"/\">Choose a company</a></main></body></html>",escape(title),escape(title),escape(message)))).into_response();
    response.extensions_mut().insert(SafeError(()));
    response
}

/// Pages for a message recipient following an unsubscribe link. They name no address,
/// profile or company, link nowhere else, and carry the `SafeError` marker so an error
/// status keeps its page instead of the JSON problem body.
pub(crate) mod recipient {
    use super::{SafeError, escape};
    use axum::{
        http::StatusCode,
        response::{Html, IntoResponse, Response},
    };

    fn page(status: StatusCode, title: &str, body: &str) -> Response {
        let mut response = (status, Html(format!("<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><meta name=\"robots\" content=\"noindex\"><title>{}</title></head><body><main><h1>{}</h1>{body}</main></body></html>", escape(title), escape(title)))).into_response();
        response.extensions_mut().insert(SafeError(()));
        response
    }
    fn message(status: StatusCode, title: &str, text: &str) -> Response {
        page(
            status,
            title,
            &format!("<p role=\"alert\">{}</p>", escape(text)),
        )
    }

    /// The `GET` page: one button, which posts the RFC 8058 one-click body.
    pub(crate) fn form(token: &str) -> Response {
        page(
            StatusCode::OK,
            "Unsubscribe",
            &format!(
                "<p>Stop receiving messages at this address.</p><form method=\"post\" action=\"/u/{}\"><input type=\"hidden\" name=\"List-Unsubscribe\" value=\"One-Click\"><button type=\"submit\">Unsubscribe</button></form>",
                escape(token)
            ),
        )
    }
    pub(crate) fn done() -> Response {
        message(
            StatusCode::OK,
            "You are unsubscribed",
            "You will not receive further messages at this address.",
        )
    }
    pub(crate) fn not_valid() -> Response {
        message(
            StatusCode::NOT_FOUND,
            "This link is not valid",
            "To stop receiving messages, reply to the message and ask to be removed.",
        )
    }
    pub(crate) fn busy() -> Response {
        message(
            StatusCode::TOO_MANY_REQUESTS,
            "Not recorded",
            "Your request was not recorded. Please try again in a moment.",
        )
    }
    pub(crate) fn too_large() -> Response {
        message(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Not recorded",
            "Your request was not recorded. Please use the Unsubscribe button.",
        )
    }
    /// Lifecycle refusals and storage errors: nothing was written.
    pub(crate) fn not_recorded() -> Response {
        message(
            StatusCode::SERVICE_UNAVAILABLE,
            "Not recorded",
            "Your request was not recorded. Please try again later, or reply to the message and ask to be removed.",
        )
    }
    /// The commit was sent but not acknowledged; a retry is safe.
    pub(crate) fn unconfirmed() -> Response {
        message(
            StatusCode::SERVICE_UNAVAILABLE,
            "Not confirmed",
            "We could not confirm your request. Please try again.",
        )
    }
}
