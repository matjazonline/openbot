//! SSRF-safe HTTPS OpenAPI/GraphQL specification fetcher and company HTTP connection operation
//! importer.
//!
//! Fetches remote specs exclusively through `guarded_http::client` + `validate_https_public_origin`
//! (no redirects, no proxies, private IPs blocked, hard `MAX_SPEC_IMPORT_BYTES` streaming bound)
//! and delegates pure parsing/compilation to `application::integrations::spec_import`.
use crate::{
    adapters::guarded_http::{self, HttpDestinationPolicy},
    app_error::{AppError, AppResult},
    application::{
        integrations::{
            catalog::mcp_directory::validate_https_public_origin,
            spec_import::{
                GeneratedConnectionOperation, MAX_SPEC_IMPORT_BYTES, ParsedSpecPreview, SpecFormat,
            },
        },
        workflow::http::HttpOrigin,
    },
};
use std::time::Duration;

const SPEC_FETCH_TIMEOUT: Duration = Duration::from_secs(15);

/// Fetches OpenAPI 3.x or GraphQL specs over HTTPS through `guarded_http`, refusing non-HTTPS
/// schemes, private/loopback/metadata IPs, redirects, and payloads larger than 2 MiB.
pub struct GuardedSpecFetcher {
    policy: HttpDestinationPolicy,
    #[cfg(test)]
    allow_loopback_test_url: bool,
}

impl GuardedSpecFetcher {
    pub fn new(policy: HttpDestinationPolicy) -> Self {
        Self {
            policy,
            #[cfg(test)]
            allow_loopback_test_url: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_loopback_test(loopback_origin: String) -> AppResult<Self> {
        let parsed = url::Url::parse(&loopback_origin)
            .map_err(|_| AppError::BadRequest("Invalid loopback test origin".into()))?;
        assert_eq!(parsed.scheme(), "http");
        assert_eq!(parsed.host_str(), Some("127.0.0.1"));
        let policy = HttpDestinationPolicy::new([loopback_origin])?;
        Ok(Self {
            policy,
            allow_loopback_test_url: true,
        })
    }

    /// Fetches a specification from `spec_url` with strict SSRF & size enforcement, then parses
    /// and compiles it pinned to `approved_origin`.
    pub async fn fetch_and_parse(
        &self,
        spec_url: &str,
        format_hint: Option<SpecFormat>,
        approved_origin: &str,
        default_graphql_path: Option<&str>,
    ) -> AppResult<ParsedSpecPreview> {
        let bytes = self.fetch_bytes(spec_url).await?;
        crate::application::workflow::http::parse_spec_for_connection(
            &bytes,
            format_hint,
            approved_origin,
            default_graphql_path,
        )
        .map_err(Into::into)
    }

    /// Fetches raw bytes from `spec_url` through `guarded_http::client` with zero redirects and a
    /// hard streaming `MAX_SPEC_IMPORT_BYTES` ceiling.
    pub async fn fetch_bytes(&self, spec_url: &str) -> AppResult<Vec<u8>> {
        let parsed = url::Url::parse(spec_url.trim())
            .map_err(|_| AppError::BadRequest("Invalid specification URL".into()))?;
        if !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.fragment().is_some()
        {
            return Err(AppError::Forbidden(
                "Specification URL must not contain credentials or fragments".into(),
            ));
        }

        let origin_str = parsed.origin().ascii_serialization();
        #[cfg(test)]
        let skip_public_check = self.allow_loopback_test_url
            && parsed.scheme() == "http"
            && parsed.host_str() == Some("127.0.0.1");
        #[cfg(not(test))]
        let skip_public_check = false;

        if !skip_public_check {
            validate_https_public_origin(&origin_str).map_err(|_| {
                AppError::Forbidden(
                    "Specification URL must use a public HTTPS origin (private/local hosts blocked)"
                        .into(),
                )
            })?;
        }

        let http_origin = HttpOrigin::parse(&origin_str)?;
        let client = guarded_http::client(&self.policy, &http_origin)
            .await
            .map_err(|_| {
                AppError::Forbidden(
                    "Specification URL refused by guarded HTTP destination policy".into(),
                )
            })?;

        let deadline = tokio::time::Instant::now() + SPEC_FETCH_TIMEOUT;
        let mut response = tokio::time::timeout_at(
            deadline,
            client
                .get(parsed.as_str())?
                .header(
                    "Accept",
                    "application/json, application/yaml, text/plain, */*",
                )
                .send(),
        )
        .await
        .map_err(|_| AppError::ServiceUnavailable("Timed out fetching specification URL".into()))?
        .map_err(|_| AppError::BadRequest("Failed to fetch specification URL".into()))?;

        // Refuse redirects explicitly (guarded_http disables redirects so 3xx arrives here).
        if response.status().is_redirection() {
            return Err(AppError::Forbidden(
                "Specification URL redirects are refused".into(),
            ));
        }
        if !response.status().is_success() {
            return Err(AppError::BadRequest(format!(
                "Specification URL returned HTTP {}",
                response.status().as_u16()
            )));
        }
        if let Some(len) = response.content_length()
            && len as usize > MAX_SPEC_IMPORT_BYTES
        {
            return Err(AppError::BadRequest(
                "Specification payload exceeds the 2 MiB size limit".into(),
            ));
        }

        let mut buf = Vec::new();
        while let Some(chunk) = tokio::time::timeout_at(deadline, response.chunk())
            .await
            .map_err(|_| {
                AppError::ServiceUnavailable("Timed out reading specification response".into())
            })?
            .map_err(|_| AppError::BadRequest("Failed reading specification response".into()))?
        {
            if buf.len().saturating_add(chunk.len()) > MAX_SPEC_IMPORT_BYTES {
                return Err(AppError::BadRequest(
                    "Specification payload exceeds the 2 MiB size limit".into(),
                ));
            }
            buf.extend_from_slice(&chunk);
        }
        if buf.is_empty() {
            return Err(AppError::BadRequest(
                "Specification response was empty".into(),
            ));
        }
        Ok(buf)
    }
}

/// Admin selection for importing one parsed OpenAPI/GraphQL operation onto a company connection.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Wired into /ui/integrations OpenAPI/GraphQL import wizard in Phase 04"
    )
)]
#[derive(Debug, Clone)]
pub(crate) struct SpecOperationSelection {
    pub operation: GeneratedConnectionOperation,
    /// Optional explicit admin override for `requires_approval`. When `None`, mutating operations
    /// default to `requires_approval = true` and read-only operations default to `false`.
    pub requires_approval_override: Option<bool>,
}

impl SpecOperationSelection {
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Wired into /ui/integrations OpenAPI/GraphQL import wizard in Phase 04"
        )
    )]
    pub(crate) fn into_validated_operation(mut self) -> AppResult<GeneratedConnectionOperation> {
        if let Some(override_flag) = self.requires_approval_override {
            self.operation.requires_approval = override_flag;
        }
        self.operation.validate()?;
        Ok(self.operation)
    }
}
