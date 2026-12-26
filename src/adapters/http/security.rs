use std::sync::Arc;

use axum::{
    extract::{Request, State},
    http::{Method, StatusCode, header},
    middleware::Next,
    response::Response,
};

use crate::infra::config::AppConfig;

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; form-action 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'";

/// Narrowed CSP applied exclusively to `GET /ui/profile/vault/{uuid}/sheets-picker` so Google
/// Identity Services and Google Picker can run without widening any other route's CSP.
const SHEETS_PICKER_CSP: &str = "default-src 'self'; script-src 'self' https://apis.google.com https://accounts.google.com https://*.gstatic.com; style-src 'self' 'unsafe-inline'; img-src 'self' data: https://*.googleusercontent.com https://*.gstatic.com; font-src 'self' https://*.gstatic.com; connect-src 'self' https://accounts.google.com https://oauth2.googleapis.com https://apis.google.com; frame-src https://docs.google.com https://drive.google.com https://accounts.google.com; form-action 'self'; object-src 'none'; base-uri 'self'; frame-ancestors 'none'";

fn is_sheets_picker_page(method: &Method, path: &str) -> bool {
    if *method != Method::GET {
        return false;
    }
    let Some(rest) = path.strip_prefix("/ui/profile/vault/") else {
        return false;
    };
    let Some((id, tail)) = rest.split_once('/') else {
        return false;
    };
    tail == "sheets-picker" && uuid::Uuid::parse_str(id).is_ok()
}

fn is_sheets_picker_route(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/ui/profile/vault/") else {
        return false;
    };
    let Some((id, tail)) = rest.split_once('/') else {
        return false;
    };
    uuid::Uuid::parse_str(id).is_ok()
        && (tail == "sheets-picker" || tail.starts_with("sheets-picker/"))
}

pub async fn browser_security(
    State(config): State<Arc<AppConfig>>,
    request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    validate_same_origin(&request, config.secure_cookies)?;
    let path = request.uri().path();
    let sensitive_callback = path.starts_with("/auth/") && path.ends_with("/callback");
    let picker_page = is_sheets_picker_page(request.method(), path);
    let picker_route = is_sheets_picker_route(path);
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    let csp = if picker_page { SHEETS_PICKER_CSP } else { CSP };
    headers.insert(header::CONTENT_SECURITY_POLICY, csp.parse().unwrap());
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, "nosniff".parse().unwrap());
    let referrer_policy = if sensitive_callback
        || picker_route
        || headers
            .get(header::REFERRER_POLICY)
            .is_some_and(|v| v == "no-referrer")
    {
        "no-referrer"
    } else {
        "same-origin"
    };
    // Preserve a stricter callback/picker policy while retaining the global privacy floor.
    headers.insert(
        header::REFERRER_POLICY,
        axum::http::HeaderValue::from_static(referrer_policy),
    );
    if sensitive_callback || picker_route {
        headers.insert(
            header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-store"),
        );
    }
    headers.insert(
        "permissions-policy",
        "camera=(), microphone=(), geolocation=()".parse().unwrap(),
    );
    headers.insert("x-frame-options", "DENY".parse().unwrap());
    if config.secure_cookies {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            "max-age=31536000; includeSubDomains".parse().unwrap(),
        );
    }
    Ok(response)
}

fn validate_same_origin(request: &Request, secure: bool) -> Result<(), StatusCode> {
    if matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS | Method::TRACE
    ) || request.uri().path().starts_with("/webhooks/")
        || request.headers().contains_key(header::AUTHORIZATION)
        || !request.headers().contains_key(header::COOKIE)
    {
        return Ok(());
    }

    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .ok_or(StatusCode::FORBIDDEN)?;
    let expected_scheme = if secure { "https" } else { "http" };
    let expected = url::Url::parse(&format!("{expected_scheme}://{host}"))
        .map_err(|_| StatusCode::FORBIDDEN)?;
    let matches = |value: &str| {
        url::Url::parse(value).is_ok_and(|url| {
            url.scheme() == expected.scheme()
                && url.host_str() == expected.host_str()
                && url.port_or_known_default() == expected.port_or_known_default()
        })
    };

    if let Some(origin) = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    {
        return matches(origin).then_some(()).ok_or(StatusCode::FORBIDDEN);
    }
    request
        .headers()
        .get(header::REFERER)
        .and_then(|value| value.to_str().ok())
        .filter(|referer| matches(referer))
        .map(|_| ())
        .ok_or(StatusCode::FORBIDDEN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;

    #[test]
    fn cookie_mutations_require_an_exact_origin() {
        let request = |origin: Option<&str>| {
            let mut builder = Request::builder()
                .method(Method::POST)
                .uri("/ui/profile")
                .header(header::HOST, "app.example:443")
                .header(header::COOKIE, "session=signed");
            if let Some(origin) = origin {
                builder = builder.header(header::ORIGIN, origin);
            }
            builder.body(Body::empty()).unwrap()
        };
        assert!(validate_same_origin(&request(Some("https://app.example:443")), true).is_ok());
        assert_eq!(
            validate_same_origin(&request(Some("https://evil.example")), true),
            Err(StatusCode::FORBIDDEN)
        );
        assert_eq!(
            validate_same_origin(&request(None), true),
            Err(StatusCode::FORBIDDEN)
        );
    }
}
