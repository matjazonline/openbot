//! Generic declarative OAuth2 + static-secret integration engine.
//!
//! Replaces vendor-specific Google OAuth/credential/renewal code with one manifest-driven
//! engine that handles PKCE (`S256`), token exchange, identity extraction, encrypted vault
//! persistence, reusable and strict-rotating renewal, and static secret adapters for any
//! validated [`ConnectorManifest`].
use crate::{
    adapters::guarded_http::{self, HttpDestinationPolicy},
    application::{
        integrations::{
            AppDefinition, AuthConfig, AuthProvider, ConnectStatus, SanitizedConnectUrl,
            connect::*,
            manifests::{
                ConnectorAuthKind, ConnectorManifest, IdentityExtractor, OAuthManifestConfig,
                OAuthRefreshPolicy, OAuthTokenAuthMethod,
            },
            private::{CredentialAdapter, CredentialCacheUpdate, InjectionMethod, TypedInjection},
            registry::{Registration, StaticCredentialAdapter},
            renewal::*,
        },
        workflow::http::HttpOrigin,
    },
    domain::integrations::{authority::ApprovedDestination, *},
};
use async_trait::async_trait;
use base64::Engine as _;
use chrono::{DateTime, Utc};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, sync::Arc};
use tokio_util::sync::CancellationToken;

mod credential;
mod http;
mod provider;
mod renewal;

pub(crate) use credential::OAuthCredentialAdapter;
use credential::*;
pub(crate) use http::OAuthHttpClient;
use http::*;
use provider::*;

/// OAuth client credentials supplied by operator configuration (or test fixtures).
#[derive(Clone)]
pub(crate) struct OAuthClientCredentials {
    pub client_id: ExternalSubject,
    pub client_secret: SecretString,
    pub redirect_url: url::Url,
}

/// Compiles any validated [`ConnectorManifest`] into a [`Registration`] ready for [`CodeOwnedRegistry`].
pub(crate) fn manifest_registration(
    manifest: &ConnectorManifest,
    oauth_creds: Option<OAuthClientCredentials>,
    http: Arc<OAuthHttpClient>,
) -> IntegrationResult<Registration> {
    manifest.validate()?;
    let app_id = manifest.app_id()?;
    let provider_id = manifest.provider_id()?;
    let config_id = manifest.config_id()?;
    let destinations: Vec<ApprovedDestination> = manifest.destinations()?;
    let capabilities = manifest.parsed_capabilities()?;
    let transport = manifest.transport_policy()?;

    match &manifest.auth_kind {
        ConnectorAuthKind::OAuth2Pkce => {
            let oauth = manifest.oauth.clone().ok_or(IntegrationError::Invalid)?;
            let creds = oauth_creds.ok_or(IntegrationError::Unavailable)?;
            let schema = CredentialSchema::parse(&oauth.credential_schema)?;
            let secret_ref =
                ClientSecretReference::parse(format!("{}-oauth-client-secret", oauth.provider_id))?;
            let adapter = Arc::new(OAuthCredentialAdapter::new(
                oauth.clone(),
                creds.client_id.clone(),
            ));
            let engine = Arc::new(OAuthProviderEngine {
                credentials: adapter.clone(),
                client_secret: creds.client_secret,
                redirect: creds.redirect_url,
                http,
            });
            let renewal = if !oauth.require_refresh_token {
                RenewalStrategy::NoRenewal
            } else {
                match oauth.refresh_policy {
                    OAuthRefreshPolicy::Reusable => {
                        RenewalStrategy::ReusableRefresh(engine.clone())
                    }
                    OAuthRefreshPolicy::StrictRotating => {
                        RenewalStrategy::StrictRotating(engine.clone())
                    }
                }
            };
            Ok(Registration {
                provider: AuthProvider {
                    id: provider_id.clone(),
                    method: AuthMethod::OAuthAuthorizationCode,
                    schema,
                },
                config: AuthConfig {
                    id: config_id.clone(),
                    provider: provider_id.clone(),
                    client_identity: creds.client_id,
                    client_secret_reference: Some(secret_ref),
                },
                app: AppDefinition {
                    id: app_id,
                    provider: provider_id,
                    config: config_id,
                    destinations,
                    capabilities,
                    transport,
                },
                adapter,
                authorization: Some(engine),
                renewal,
            })
        }
        ConnectorAuthKind::BearerToken
        | ConnectorAuthKind::ApiKeyHeader { .. }
        | ConnectorAuthKind::BasicAuth => {
            let adapter = match &manifest.auth_kind {
                ConnectorAuthKind::BearerToken => StaticCredentialAdapter::bearer(),
                ConnectorAuthKind::ApiKeyHeader { header } => {
                    StaticCredentialAdapter::api_key_header(header)?
                }
                ConnectorAuthKind::BasicAuth => StaticCredentialAdapter::basic(),
                ConnectorAuthKind::OAuth2Pkce => unreachable!(),
            };
            Ok(Registration {
                provider: AuthProvider {
                    id: provider_id.clone(),
                    method: AuthMethod::StaticSecret,
                    schema: CredentialSchema::parse("static-v1")?,
                },
                config: AuthConfig {
                    id: config_id.clone(),
                    provider: provider_id.clone(),
                    client_identity: ExternalSubject::parse(format!("openbot-{}", manifest.id))?,
                    client_secret_reference: None,
                },
                app: AppDefinition {
                    id: app_id,
                    provider: provider_id,
                    config: config_id,
                    destinations,
                    capabilities,
                    transport,
                },
                adapter: Arc::new(adapter),
                authorization: None,
                renewal: RenewalStrategy::NoRenewal,
            })
        }
    }
}

/// Convenience builder for the first-party Gmail manifest registration (used by test fixtures).
#[cfg(test)]
pub(crate) fn gmail_registration(
    client: ExternalSubject,
    secret: SecretString,
    redirect: url::Url,
    http: Arc<OAuthHttpClient>,
) -> IntegrationResult<Registration> {
    let manifest = crate::application::integrations::manifests::builtin_manifest("gmail")?;
    manifest_registration(
        &manifest,
        Some(OAuthClientCredentials {
            client_id: client,
            client_secret: secret,
            redirect_url: redirect,
        }),
        http,
    )
}
