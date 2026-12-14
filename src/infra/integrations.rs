use crate::{
    adapters::{
        guarded_http::HttpDestinationPolicy,
        integrations::{
            catalog::{GuardedMcpDirectoryFetcher, McpDirectoryInstaller},
            gateways::ExternalConnectorGateway,
            oauth_engine::{OAuthClientCredentials, OAuthHttpClient, manifest_registration},
            oauth_state::SignedConnectState,
            spec_import::GuardedSpecFetcher,
        },
        persistence::{
            PostgresPersistence, integration_bindings::PostgresIntegrationBindings,
            integration_connect_authority::PostgresConnectAuthority, integrations::PostgresVault,
        },
    },
    application::{
        integrations::{
            catalog::{
                CatalogService, CatalogSource, ExternalGatewayKind, FirstPartyManifestSource,
                mcp_directory::{DEFAULT_MCP_DIRECTORY_CACHE_TTL, McpDirectorySource},
            },
            connect::ConnectService,
            manifests::{ConnectorAuthKind, builtin_manifests},
            registry::{CodeOwnedRegistry, static_registry},
            *,
        },
        use_cases::integration_binding::IntegrationBindings,
    },
    domain::integrations::*,
    infra::config::{
        AppConfig, ExternalGatewaysConfig, GoogleOAuthConfig, IntegrationOAuthConfig,
        McpDirectoryConfig,
    },
};
use secrecy::SecretString;
use std::{collections::BTreeMap, sync::Arc};
struct StaticAppCatalog(BTreeMap<String, String>);

impl crate::application::workflow::decisions::IntegrationCardAppCatalog for StaticAppCatalog {
    fn resolve_connect_app(&self, app_slug: &str) -> Option<String> {
        self.0.get(app_slug).cloned()
    }
}

pub(super) struct IntegrationServices {
    pub gateway: Arc<dyn IntegrationGateway>,
    pub bindings: Arc<dyn IntegrationBindings>,
    pub discovery: Arc<dyn crate::application::use_cases::mcp::McpIntegrationDiscovery>,
    pub catalog: Arc<CatalogService>,
    pub spec_fetcher: Arc<GuardedSpecFetcher>,
    pub mcp_directory_installer: Arc<McpDirectoryInstaller>,
    pub mcp_directory_configured: bool,
    pub external_gateways: Arc<BTreeMap<ExternalGatewayKind, Arc<ExternalConnectorGateway>>>,
    pub card_app_catalog:
        Arc<dyn crate::application::workflow::decisions::IntegrationCardAppCatalog>,
}
pub(super) fn gateway(
    p: &PostgresPersistence,
    c: &AppConfig,
    mcp: Arc<dyn crate::application::services::mcp_client::McpClient>,
    memory_url: Option<&str>,
) -> anyhow::Result<IntegrationServices> {
    let mcp_directory_config = McpDirectoryConfig::from_env();
    let gateways_config = ExternalGatewaysConfig::from_env()?;
    gateway_with_config(p, c, mcp, memory_url, mcp_directory_config, gateways_config)
}

pub(super) fn gateway_with_config(
    p: &PostgresPersistence,
    c: &AppConfig,
    mcp: Arc<dyn crate::application::services::mcp_client::McpClient>,
    memory_url: Option<&str>,
    mcp_directory_config: McpDirectoryConfig,
    gateways_config: ExternalGatewaysConfig,
) -> anyhow::Result<IntegrationServices> {
    // No integration call may reach the memory service either (phase 05 E5).
    let http = match memory_url {
        Some(url) => HttpDestinationPolicy::default().reserving(url)?,
        None => HttpDestinationPolicy::default(),
    };
    let oauth_config = IntegrationOAuthConfig::from_env()?;
    let registry = Arc::new(configured_registry_with_oauth(
        c,
        GoogleOAuthConfig::from_env(),
        &oauth_config,
        http.clone(),
    )?);
    let vault = PostgresVault::with_registry(p.clone(), registry.clone());
    let bindings = Arc::new(PostgresIntegrationBindings {
        persistence: p.clone(),
        vault: vault.clone(),
    });
    let connect = Arc::new(ConnectService {
        registry: registry.clone(),
        store: Arc::new(vault.clone()),
        codec: Arc::new(SignedConnectState::new(&c.jwt_secret)),
        authority: Arc::new(PostgresConnectAuthority {
            persistence: p.clone(),
        }),
    });
    let spec_fetcher = Arc::new(GuardedSpecFetcher::new(http.clone()));
    let mcp_directory_configured = mcp_directory_config.index_url.is_some();
    let mcp_directory_source = McpDirectorySource::new(
        mcp_directory_config.index_url,
        Arc::new(GuardedMcpDirectoryFetcher::new(http.clone())),
        DEFAULT_MCP_DIRECTORY_CACHE_TTL,
    );
    let mut app_names: BTreeMap<String, String> = BTreeMap::new();
    if let Ok(manifests) = builtin_manifests() {
        for manifest in manifests {
            if let Ok(apps) = manifest.apps() {
                for app in apps {
                    app_names.insert(app.id, app.display_name);
                }
            }
        }
    }
    for app in registry.binding_apps() {
        let slug = app.id.as_str().to_owned();
        app_names
            .entry(slug.clone())
            .or_insert_with(|| match slug.as_str() {
                "static-bearer" => "Bearer Token".to_owned(),
                "static-api-key" => "API Key".to_owned(),
                _ => slug,
            });
    }
    let card_app_catalog: Arc<
        dyn crate::application::workflow::decisions::IntegrationCardAppCatalog,
    > = Arc::new(StaticAppCatalog(app_names));
    let execution = Arc::new(
        crate::application::integrations::execute::AuthenticatedExecution {
            registry,
            credentials: Arc::new(vault.clone()),
            transports: Arc::new(
                crate::adapters::integrations::execution::IntegrationTransports {
                    http: http.clone(),
                    mcp,
                },
            ),
        },
    );
    let gateway = vault.gateway(bindings.clone(), connect, execution);
    let discovery = Arc::new(crate::adapters::persistence::PostgresMcpDiscovery {
        vault,
        gateway: gateway.clone(),
    });
    let persistence_arc = Arc::new(p.clone());
    let mcp_directory_installer = Arc::new(McpDirectoryInstaller::new(persistence_arc.clone()));
    let mut catalog_sources: Vec<Arc<dyn CatalogSource>> = vec![
        Arc::new(FirstPartyManifestSource::builtin()),
        Arc::new(mcp_directory_source),
    ];
    let mut external_gateways = BTreeMap::new();
    for entry in gateways_config.entries {
        let gw = Arc::new(
            ExternalConnectorGateway::new(
                entry.kind,
                entry.custom_origin.as_deref(),
                http.clone(),
                entry.api_key,
                persistence_arc.clone(),
                gateway.clone(),
                bindings.clone(),
            )
            .map_err(|err| anyhow::anyhow!("Invalid external gateway configuration: {err}"))?,
        );
        catalog_sources.push(gw.clone());
        external_gateways.insert(entry.kind, gw);
    }
    let catalog = Arc::new(CatalogService::new(catalog_sources));
    Ok(IntegrationServices {
        gateway,
        bindings,
        discovery,
        catalog,
        spec_fetcher,
        mcp_directory_installer,
        mcp_directory_configured,
        external_gateways: Arc::new(external_gateways),
        card_app_catalog,
    })
}

fn callback_base_url(c: &AppConfig) -> anyhow::Result<String> {
    let domain = c.app_domain_name.trim_end_matches('/');
    let base = if domain.contains("://") {
        domain.to_owned()
    } else {
        format!(
            "{}://{domain}",
            if domain.starts_with("localhost") || domain.starts_with("127.0.0.1") {
                "http"
            } else {
                "https"
            }
        )
    };
    Ok(base)
}

fn provider_redirect_url(base: &str, provider_id: &str) -> anyhow::Result<url::Url> {
    let redirect = url::Url::parse(&format!("{base}/auth/integrations/{provider_id}/callback"))?;
    anyhow::ensure!(
        (redirect.scheme() == "https"
            || (redirect.scheme() == "http"
                && matches!(
                    redirect.host_str(),
                    Some("localhost" | "127.0.0.1" | "[::1]")
                )))
            && redirect.username().is_empty()
            && redirect.password().is_none()
            && redirect.query().is_none()
            && redirect.fragment().is_none(),
        "Invalid integration callback base URL"
    );
    Ok(redirect)
}

#[cfg(test)]
pub(crate) fn configured_registry(
    c: &AppConfig,
    google: Option<GoogleOAuthConfig>,
) -> anyhow::Result<CodeOwnedRegistry> {
    configured_registry_with_oauth(
        c,
        google,
        &IntegrationOAuthConfig::default(),
        HttpDestinationPolicy::default(),
    )
}

pub(crate) fn configured_registry_with_oauth(
    c: &AppConfig,
    google: Option<GoogleOAuthConfig>,
    oauth_config: &IntegrationOAuthConfig,
    http_policy: HttpDestinationPolicy,
) -> anyhow::Result<CodeOwnedRegistry> {
    let mut registry = static_registry();
    let oauth_http = Arc::new(OAuthHttpClient::new(http_policy));
    let base = callback_base_url(c)?;

    for manifest in builtin_manifests()? {
        match &manifest.auth_kind {
            ConnectorAuthKind::OAuth2Pkce => {
                let Some(oauth) = &manifest.oauth else {
                    continue;
                };
                let creds = if let Some(explicit) = oauth_config.for_prefix(&oauth.env_prefix) {
                    Some((explicit.client_id.clone(), explicit.client_secret.clone()))
                } else if oauth.env_prefix == "GOOGLE" {
                    google.as_ref().map(|g| {
                        (
                            g.client_id.clone(),
                            SecretString::from(g.client_secret.clone()),
                        )
                    })
                } else {
                    None
                };
                let Some((client_id, client_secret)) = creds else {
                    continue;
                };
                let redirect_url = provider_redirect_url(&base, &oauth.provider_id)?;
                // One app per capability bundle, each asking for only its own scopes
                // (finding 02 #4).
                for app in manifest.apps()? {
                    let entry = manifest_registration(
                        &app,
                        Some(OAuthClientCredentials {
                            client_id: ExternalSubject::parse(client_id.clone())?,
                            client_secret: client_secret.clone(),
                            redirect_url: redirect_url.clone(),
                        }),
                        oauth_http.clone(),
                    )?;
                    registry.register_with_manifest(entry, app)?;
                }
            }
            ConnectorAuthKind::BearerToken
            | ConnectorAuthKind::ApiKeyHeader { .. }
            | ConnectorAuthKind::BasicAuth => {
                for app in manifest.apps()? {
                    let entry = manifest_registration(&app, None, oauth_http.clone())?;
                    registry.register_with_manifest(entry, app)?;
                }
            }
        }
    }

    Ok(registry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::config::IntegrationOAuthCredentials;

    #[test]
    fn integration_portability_production_composition_registers_no_test_provider_or_app() {
        let config = AppConfig::for_test();
        for google in [
            None,
            Some(GoogleOAuthConfig {
                client_id: "production-composition-fixture-client".into(),
                client_secret: "not-a-live-secret".into(),
            }),
        ] {
            let enabled = google.is_some();
            let registry = configured_registry(&config, google).unwrap();
            assert!(
                registry
                    .get(&AppId::parse("static-bearer").unwrap())
                    .is_ok()
            );
            assert!(
                registry
                    .get(&AppId::parse("static-api-key").unwrap())
                    .is_ok()
            );
            assert!(registry.get(&AppId::parse("stripe").unwrap()).is_ok());
            // Finding 02 #4: one app per capability bundle, none for the whole manifest.
            for app in [
                "gmail-read_only",
                "gmail-send_and_write",
                "google_calendar-read_only",
                "google_calendar-events_write",
            ] {
                assert_eq!(
                    registry.get(&AppId::parse(app).unwrap()).is_ok(),
                    enabled,
                    "{app}"
                );
            }
            for app in [
                "gmail",
                "google_calendar",
                "hubspot-read_only",
                "microsoft_outlook",
            ] {
                assert!(registry.get(&AppId::parse(app).unwrap()).is_err(), "{app}");
            }
            for fixture in [
                "portable-key-fixture",
                "workspace-reader",
                "workspace-writer",
                "workspace-other-client",
                "workspace-strict",
                "gmail-mcp-fixture",
            ] {
                assert!(
                    registry.get(&AppId::parse(fixture).unwrap()).is_err(),
                    "{fixture}"
                );
            }
            for app in registry.binding_apps() {
                assert!(matches!(
                    app.provider.as_str(),
                    "static-bearer" | "static-api-key" | "google" | "stripe"
                ));
            }
        }
    }

    #[test]
    fn connector_registry_activates_only_configured_oauth_vendors() {
        let config = AppConfig::for_test();
        let mut oauth = IntegrationOAuthConfig::default();
        oauth.vendors.insert(
            "HUBSPOT".into(),
            IntegrationOAuthCredentials {
                client_id: "hs-client".into(),
                client_secret: SecretString::from("hs-secret"),
            },
        );
        oauth.vendors.insert(
            "MICROSOFT".into(),
            IntegrationOAuthCredentials {
                client_id: "ms-client".into(),
                client_secret: SecretString::from("ms-secret"),
            },
        );
        assert!(
            !format!("{oauth:?}").contains("hs-secret"),
            "IntegrationOAuthCredentials Debug output must redact client_secret"
        );
        let registry =
            configured_registry_with_oauth(&config, None, &oauth, HttpDestinationPolicy::default())
                .unwrap();
        // Finding 02 #4: each bundle is its own app with only its own capabilities and rules.
        let read_only = AppId::parse("hubspot-read_only").unwrap();
        let crm_write = AppId::parse("hubspot-crm_write").unwrap();
        assert_eq!(
            registry.manifest(&read_only).map(|m| m.id.as_str()),
            Some("hubspot-read_only")
        );
        let read_only_app = &registry.get(&read_only).unwrap().app;
        assert_eq!(
            read_only_app
                .capabilities
                .iter()
                .map(|capability| capability.as_str())
                .collect::<Vec<_>>(),
            ["hubspot.crm.read"]
        );
        assert!(registry.get(&crm_write).unwrap().app.capabilities.len() == 2);
        assert!(registry.get(&AppId::parse("hubspot").unwrap()).is_err());
        // Two HubSpot apps, two Outlook apps and Stripe.
        assert_eq!(registry.manifests().len(), 5);
        assert!(
            registry
                .get(&AppId::parse("microsoft_outlook-read_only").unwrap())
                .is_ok()
        );
        assert!(registry.get(&AppId::parse("stripe").unwrap()).is_ok());
        assert!(registry.get(&AppId::parse("gmail").unwrap()).is_err());
        assert!(registry.get(&AppId::parse("github").unwrap()).is_err());
        assert!(registry.get(&AppId::parse("linear").unwrap()).is_err());
        assert!(registry.get(&AppId::parse("notion").unwrap()).is_err());
    }

    #[test]
    fn connector_registry_env_prefixes_cover_every_builtin_oauth_manifest() {
        for manifest in builtin_manifests().unwrap() {
            if let Some(oauth) = &manifest.oauth {
                assert!(
                    IntegrationOAuthConfig::VENDOR_PREFIXES.contains(&oauth.env_prefix.as_str()),
                    "missing env_prefix {} in IntegrationOAuthConfig::VENDOR_PREFIXES",
                    oauth.env_prefix
                );
            }
        }
    }

    /// Finding 02 #12: a half-configured vendor stops startup with an error naming both keys,
    /// returned to the caller rather than panicking.
    #[test]
    fn connector_registry_half_configured_oauth_vendor_fails_closed() {
        for (set, vendor) in [
            ("INTEGRATION_HUBSPOT_CLIENT_ID", "HUBSPOT"),
            ("INTEGRATION_LINEAR_CLIENT_SECRET", "LINEAR"),
        ] {
            let error = IntegrationOAuthConfig::from_lookup(|key| {
                (key == set).then(|| "only-one-set".to_owned())
            })
            .unwrap_err()
            .to_string();
            assert!(
                error.contains(&format!(
                    "INTEGRATION_{vendor}_CLIENT_ID and INTEGRATION_{vendor}_CLIENT_SECRET"
                )),
                "{error}"
            );
        }
        assert!(IntegrationOAuthConfig::from_lookup(|_| None).is_ok());
    }

    #[tokio::test]
    async fn integration_composition_wires_mcp_installer_and_configured_gateways() {
        let Some(pool) = crate::adapters::persistence::test_support::test_pool().await else {
            return;
        };
        let p = PostgresPersistence::with_credential_cipher(
            pool,
            crate::adapters::persistence::credentials::CredentialCipher::for_test(),
        );
        let mut config = AppConfig::for_test();
        config.app_domain_name = "https://app.openbot.test".into();
        let mcp_client: Arc<dyn crate::services::mcp_client::McpClient> =
            Arc::new(crate::adapters::mcp::HttpMcpClient::new(
                crate::adapters::mcp::policy::EndpointPolicy::default(),
            ));

        // 1. Air-gapped default: zero external gateways, MCP directory not configured.
        let air_gapped = gateway_with_config(
            &p,
            &config,
            mcp_client.clone(),
            None,
            McpDirectoryConfig::default(),
            ExternalGatewaysConfig::default(),
        )
        .expect("air-gapped composition");
        assert!(!air_gapped.mcp_directory_configured);
        assert!(air_gapped.external_gateways.is_empty());

        // 2. Configured MCP directory + Composio & ActionGateway: all wired in composition.
        let configured = gateway_with_config(
            &p,
            &config,
            mcp_client,
            None,
            McpDirectoryConfig {
                index_url: Some("https://mcp.openbot.example/index.json".into()),
            },
            ExternalGatewaysConfig::from_lookup(|k| match k {
                "INTEGRATION_GATEWAY_COMPOSIO_ENABLED" => Some("true".into()),
                "INTEGRATION_GATEWAY_ACTION_URL" => {
                    Some("https://actions.acme-cloud.example".into())
                }
                _ => None,
            })
            .unwrap(),
        )
        .expect("configured composition");
        assert!(configured.mcp_directory_configured);
        assert_eq!(configured.external_gateways.len(), 2);
        assert!(
            configured
                .external_gateways
                .contains_key(&ExternalGatewayKind::Composio)
        );
        assert!(
            configured
                .external_gateways
                .contains_key(&ExternalGatewayKind::ActionGateway)
        );
        // Verify McpDirectoryInstaller, card_app_catalog, and registered card steps (AC3).
        let _installer: Arc<McpDirectoryInstaller> = configured.mcp_directory_installer;
        assert!(
            configured
                .card_app_catalog
                .resolve_connect_app("gmail-read_only")
                .is_some()
        );
        assert!(
            configured
                .card_app_catalog
                .resolve_connect_app("nonexistent-app-slug")
                .is_none()
        );
        assert!(
            crate::application::workflow::registry::TYPES.contains(&"integration.request_connect")
        );
        assert!(
            crate::application::workflow::registry::TYPES.contains(&"integration.request_secret")
        );
    }
}
