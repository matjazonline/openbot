//! Server-rendered HTMX authoring workspace for `/ui/integrations`, OpenAPI/GraphQL import
//! preview wizard, in-chat `ConnectAppCard` / `RequestSecretCard` fragments, and authenticated
//! `/ui/profile/vault/connect` & `/ui/profile/vault/request-secret` consent screens.
//!
//! Strictly CSP-safe (zero inline scripts or event handlers), escapes every untrusted text node
//! and attribute value, uses only daisyUI v5 / Tailwind classes already compiled in `assets/app.css`,
//! and never reflects submitted secrets in rendered markup.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use uuid::Uuid;

use super::{
    MailboxUser, UiSection, UiShell, base_layout, escape_html_attr, escape_html_text, ui_shell,
};
use crate::{
    application::{
        integrations::{
            ConnectApp,
            catalog::{CatalogAuthMode, CatalogEntry, CatalogSourceKind, ExternalGatewayKind},
            spec_import::{
                GeneratedConnectionOperation, ParsedSpecPreview, SkippedOperation, SpecFormat,
            },
        },
        ports::administration::ManagedUnit,
        workflow::http::HttpConnection,
    },
    domain::{
        entities::{
            company::Company,
            mcp::CompanyMcpConnection,
            transport::{InteractivePrompt, InteractivePromptKind},
        },
        integrations::{AccountStatus, ConnectedAccount},
    },
};

mod catalog;
mod connections;
mod spec_import;
mod vault;

pub use catalog::*;
use connections::*;
pub use spec_import::*;
pub use vault::*;

pub(super) fn auth_modes_label(modes: &[CatalogAuthMode]) -> String {
    modes
        .iter()
        .map(|mode| match mode {
            CatalogAuthMode::OAuth2Pkce => "OAuth 2.0 (PKCE)".to_string(),
            CatalogAuthMode::ApiKeyHeader { header } => format!("API Key ({header})"),
            CatalogAuthMode::BearerToken => "Bearer Token".to_string(),
            CatalogAuthMode::BasicAuth => "HTTP Basic Auth".to_string(),
            CatalogAuthMode::McpNone => "MCP (No Auth)".to_string(),
            CatalogAuthMode::McpBearer => "MCP (Bearer)".to_string(),
            CatalogAuthMode::GatewayManaged { gateway } => {
                format!("Gateway ({})", gateway.display_name())
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn sanitize_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push('-');
        }
        if out.len() >= 64 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "api-credential".to_string()
    } else {
        trimmed
    }
}
