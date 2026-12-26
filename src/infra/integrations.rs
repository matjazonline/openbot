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
            manifests::{ConnectorAuthKind, GOOGLE_MCP_PREFIX, builtin_manifests},
            registry::{CodeOwnedRegistry, static_registry},
            *,
        },
        use_cases::integration_binding::IntegrationBindings,
    },
    domain::integrations::*,
    infra::config::{
        AppConfig, ExternalGatewaysConfig, GoogleOAuthConfig, GooglePickerClientConfig,
        GooglePickerConfig, IntegrationOAuthConfig, McpDirectoryConfig,
    },
};
#[cfg(test)]
use secrecy::SecretString;
use std::{collections::BTreeMap, sync::Arc};
struct StaticAppCatalog {
    names: BTreeMap<String, String>,
    scopes: BTreeMap<String, Vec<String>>,
}

impl crate::application::workflow::decisions::IntegrationCardAppCatalog for StaticAppCatalog {
    fn resolve_connect_app(&self, app_slug: &str) -> Option<String> {
        self.names.get(app_slug).cloned()
    }
    fn connect_scopes(&self, app_slug: &str) -> Option<Vec<String>> {
        self.scopes.get(app_slug).cloned()
    }
}

pub(crate) struct IntegrationServices {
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
    pub google_picker: Option<GooglePickerClientConfig>,
}
pub(super) fn gateway(
    p: &PostgresPersistence,
    c: &AppConfig,
    mcp: Arc<dyn crate::application::services::mcp_client::McpClient>,
    memory_url: Option<&str>,
) -> anyhow::Result<IntegrationServices> {
    let login = GoogleOAuthConfig::from_env();
    gateway_with_config(
        p,
        c,
        mcp,
        memory_url,
        GatewayConfig {
            mcp_directory_config: McpDirectoryConfig::from_env(),
            gateways_config: ExternalGatewaysConfig::from_env()?,
            login_client_id: login.as_ref().map(|login| login.client_id.as_str()),
            oauth: IntegrationOAuthConfig::from_env()?,
            google_picker: GooglePickerConfig::from_env()?,
            #[cfg(test)]
            scripted_oauth: None,
        },
    )
}

#[derive(Default)]
struct GatewayConfig<'a> {
    mcp_directory_config: McpDirectoryConfig,
    gateways_config: ExternalGatewaysConfig,
    login_client_id: Option<&'a str>,
    oauth: IntegrationOAuthConfig,
    google_picker: Option<GooglePickerConfig>,
    #[cfg(test)]
    scripted_oauth: Option<Arc<OAuthHttpClient>>,
}

fn gateway_with_config(
    p: &PostgresPersistence,
    c: &AppConfig,
    mcp: Arc<dyn crate::application::services::mcp_client::McpClient>,
    memory_url: Option<&str>,
    setup: GatewayConfig<'_>,
) -> anyhow::Result<IntegrationServices> {
    let google_mcp_client_id = setup
        .oauth
        .for_prefix(GOOGLE_MCP_PREFIX)
        .map(|creds| creds.client_id.as_str());
    if let (Some(agent), Some(login)) = (google_mcp_client_id, setup.login_client_id)
        && agent == login
    {
        anyhow::bail!("INTEGRATION_GOOGLE_MCP_CLIENT_ID must differ from GOOGLE_OAUTH_CLIENT_ID");
    }
    let google_picker = setup
        .google_picker
        .map(|picker| picker.bind_to_google_mcp(google_mcp_client_id))
        .transpose()?;
    // No integration call may reach the memory service either (phase 05 E5).
    let http = match memory_url {
        Some(url) => HttpDestinationPolicy::default().reserving(url)?,
        None => HttpDestinationPolicy::default(),
    };
    let oauth_http = Arc::new(OAuthHttpClient::new(http.clone()));
    #[cfg(test)]
    let oauth_http = setup.scripted_oauth.unwrap_or(oauth_http);
    let manifests = builtin_manifests()?;
    let registry = Arc::new(configured_registry_inner(c, &setup.oauth, oauth_http)?);
    let GatewayConfig {
        mcp_directory_config,
        gateways_config,
        ..
    } = setup;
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
    for manifest in manifests {
        for app in manifest.apps()? {
            app_names.insert(app.id, app.display_name);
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
    > = Arc::new(StaticAppCatalog {
        names: app_names,
        scopes: registry
            .connectable()
            .into_iter()
            .map(|app| (app.id.as_str().to_owned(), app.requested_scopes))
            .collect(),
    });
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
        Arc::new(FirstPartyManifestSource::from_manifests(
            manifests.to_vec(),
        )?),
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
        google_picker,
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
pub(crate) fn configured_registry(c: &AppConfig) -> anyhow::Result<CodeOwnedRegistry> {
    configured_registry_with_oauth(
        c,
        &IntegrationOAuthConfig::default(),
        HttpDestinationPolicy::default(),
    )
}

#[cfg(test)]
pub(crate) fn configured_registry_with_oauth(
    c: &AppConfig,
    oauth_config: &IntegrationOAuthConfig,
    http_policy: HttpDestinationPolicy,
) -> anyhow::Result<CodeOwnedRegistry> {
    configured_registry_inner(c, oauth_config, Arc::new(OAuthHttpClient::new(http_policy)))
}

fn configured_registry_inner(
    c: &AppConfig,
    oauth_config: &IntegrationOAuthConfig,
    oauth_http: Arc<OAuthHttpClient>,
) -> anyhow::Result<CodeOwnedRegistry> {
    let mut registry = static_registry();
    let base = callback_base_url(c)?;

    for manifest in builtin_manifests()? {
        match &manifest.auth_kind {
            ConnectorAuthKind::OAuth2Pkce => {
                let Some(oauth) = &manifest.oauth else {
                    continue;
                };
                let Some(credentials) = oauth_config.for_prefix(&oauth.env_prefix) else {
                    continue;
                };
                let redirect_url = provider_redirect_url(&base, &oauth.provider_id)?;
                // One app per capability bundle, each asking for only its own scopes
                // (finding 02 #4).
                for app in manifest.apps()? {
                    let entry = manifest_registration(
                        &app,
                        Some(OAuthClientCredentials {
                            client_id: ExternalSubject::parse(credentials.client_id.clone())?,
                            client_secret: credentials.client_secret.clone(),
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
pub(crate) fn services_with_scripted_oauth(
    persistence: &PostgresPersistence,
    config: &AppConfig,
    oauth: &IntegrationOAuthConfig,
    oauth_http: Arc<OAuthHttpClient>,
    mcp: Arc<dyn crate::application::services::mcp_client::McpClient>,
) -> anyhow::Result<IntegrationServices> {
    gateway_with_config(
        persistence,
        config,
        mcp,
        None,
        GatewayConfig {
            oauth: oauth.clone(),
            scripted_oauth: Some(oauth_http),
            ..Default::default()
        },
    )
}

#[cfg(test)]
pub(crate) fn registry_with_scripted_oauth(
    config: &AppConfig,
    oauth: &IntegrationOAuthConfig,
    http: Arc<OAuthHttpClient>,
) -> anyhow::Result<CodeOwnedRegistry> {
    configured_registry_inner(config, oauth, http)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::config::IntegrationOAuthCredentials;

    #[test]
    fn integration_portability_production_composition_registers_no_test_provider_or_app() {
        let config = AppConfig::for_test();
        for oauth in [
            IntegrationOAuthConfig::default(),
            google_mcp_tests::oauth_pair(GOOGLE_MCP_PREFIX, "production-agent-fixture"),
        ] {
            let enabled = oauth.for_prefix(GOOGLE_MCP_PREFIX).is_some();
            let registry =
                configured_registry_with_oauth(&config, &oauth, HttpDestinationPolicy::default())
                    .unwrap();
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
            // Each Google app uses its own reviewed capability bundle.
            for app in [
                "gmail_mcp-read_only",
                "gmail_mcp-reply_draft",
                "calendar_mcp-read_only",
                "calendar_mcp-create_event",
                "sheets_mcp",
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
                "gmail_mcp",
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
                "reusable-oauth-mcp-fixture",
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
            configured_registry_with_oauth(&config, &oauth, HttpDestinationPolicy::default())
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
            GatewayConfig::default(),
        )
        .expect("air-gapped composition");
        assert!(!air_gapped.mcp_directory_configured);
        assert!(air_gapped.external_gateways.is_empty());

        // 2. Configured MCP directory + ActionGateway: all wired in composition.
        let configured = gateway_with_config(
            &p,
            &config,
            mcp_client,
            None,
            GatewayConfig {
                mcp_directory_config: McpDirectoryConfig {
                    index_url: Some("https://mcp.openbot.example/index.json".into()),
                },
                gateways_config: ExternalGatewaysConfig::from_lookup(|k| match k {
                    "INTEGRATION_GATEWAY_ACTION_URL" => {
                        Some("https://actions.acme-cloud.example".into())
                    }
                    _ => None,
                })
                .unwrap(),
                ..Default::default()
            },
        )
        .expect("configured composition");
        assert!(configured.mcp_directory_configured);
        assert_eq!(configured.external_gateways.len(), 1);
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
                .resolve_connect_app("gmail_mcp-read_only")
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

#[cfg(test)]
mod google_mcp_tests {
    use super::*;
    use crate::application::integrations::catalog::{
        CatalogConnectionKind, CatalogQuery, CatalogSourceKind,
    };
    use crate::application::integrations::manifests::{
        ConnectorManifest, GMAIL_MCP_ENDPOINT, builtin_manifest,
    };
    use crate::infra::config::IntegrationOAuthCredentials;

    pub(super) fn oauth_pair(prefix: &str, id: &str) -> IntegrationOAuthConfig {
        IntegrationOAuthConfig {
            vendors: BTreeMap::from([(
                prefix.into(),
                IntegrationOAuthCredentials {
                    client_id: id.into(),
                    client_secret: SecretString::from("synthetic-secret"),
                },
            )]),
        }
    }

    #[tokio::test]
    async fn vault_google_e2e_mcp_production_registry() {
        let config = AppConfig::for_test();
        let pool = sqlx::PgPool::connect_lazy("postgres://unused@127.0.0.1:1/unused").unwrap();
        let persistence = PostgresPersistence::new(pool);
        let mcp = Arc::new(crate::adapters::mcp::HttpMcpClient::new(
            crate::adapters::mcp::policy::EndpointPolicy::default(),
        ));
        let login = GoogleOAuthConfig {
            client_id: "login-client".into(),
            client_secret: "test-secret".into(),
        };
        let reused_client = gateway_with_config(
            &persistence,
            &config,
            mcp.clone(),
            None,
            GatewayConfig {
                login_client_id: Some(&login.client_id),
                oauth: oauth_pair(GOOGLE_MCP_PREFIX, &login.client_id),
                ..Default::default()
            },
        );
        assert_eq!(
            reused_client.err().unwrap().to_string(),
            "INTEGRATION_GOOGLE_MCP_CLIENT_ID must differ from GOOGLE_OAUTH_CLIENT_ID"
        );
        let agent = oauth_pair(GOOGLE_MCP_PREFIX, "agent-client");
        let retired = [
            "gmail",
            "gmail-read_only",
            "gmail-send_and_write",
            "google_calendar",
            "google_calendar-read_only",
            "google_calendar-events_write",
        ];
        for (login_client_id, oauth) in [
            (
                Some(login.client_id.as_str()),
                IntegrationOAuthConfig::default(),
            ),
            (None, agent),
        ] {
            let login_page =
                crate::adapters::http::pages::login_page(login_client_id.is_some(), false);
            assert_eq!(
                login_page.contains("/auth/google/login"),
                login_client_id.is_some()
            );
            let agent_configured = oauth.for_prefix(GOOGLE_MCP_PREFIX).is_some();
            let services = gateway_with_config(
                &persistence,
                &config,
                mcp.clone(),
                None,
                GatewayConfig {
                    login_client_id,
                    oauth,
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(!services.mcp_directory_configured);
            let available = services.gateway.connectable_apps().await.unwrap();
            assert!(
                !available
                    .iter()
                    .any(|app| retired.contains(&app.id.as_str())),
                "retired Google HTTP app appears in the production registry"
            );
            assert!(
                !services
                    .gateway
                    .binding_apps()
                    .await
                    .unwrap()
                    .iter()
                    .any(|app| retired.contains(&app.id.as_str()))
            );
            let catalog = services
                .catalog
                .search(&CatalogQuery {
                    source_kind: Some(CatalogSourceKind::FirstPartyManifest),
                    ..Default::default()
                })
                .await
                .unwrap();
            assert!(
                !catalog
                    .iter()
                    .any(|entry| retired.contains(&entry.entry_id.as_str()))
            );
            let google: std::collections::BTreeSet<_> = available
                .iter()
                .filter(|app| app.provider.as_str() == "google")
                .map(|app| app.id.as_str())
                .collect();
            let expected = if agent_configured {
                [
                    "gmail_mcp-read_only",
                    "gmail_mcp-reply_draft",
                    "calendar_mcp-read_only",
                    "calendar_mcp-create_event",
                    "sheets_mcp",
                ]
                .into_iter()
                .collect()
            } else {
                std::collections::BTreeSet::new()
            };
            assert_eq!(google, expected);
        }
    }

    #[test]
    fn calendar_mcp_availability_calendar_only() {
        let config = AppConfig::for_test();
        let oauth = oauth_pair(GOOGLE_MCP_PREFIX, "calendar-only-agent-client");
        let http = Arc::new(OAuthHttpClient::new(HttpDestinationPolicy::default()));
        let registry = registry_with_scripted_oauth(&config, &oauth, http).unwrap();
        let app = AppId::parse("calendar_mcp-read_only").unwrap();
        let manifest = registry
            .manifest(&app)
            .expect("Calendar-only availability needs an independent reviewed app");
        let policy = manifest
            .mcp
            .as_ref()
            .expect("Calendar self-mode MCP policy");
        for tool in ["list_events", "get_event", "suggest_time"] {
            assert!(policy.tool(tool).unwrap().read_only());
        }
        assert!(policy.tool("create_event").is_err());
    }

    #[tokio::test]
    async fn gmail_mcp_oauth_configuration_and_catalog() {
        let config = AppConfig::for_test();
        let http = Arc::new(OAuthHttpClient::new(HttpDestinationPolicy::default()));
        let oauth = oauth_pair("GITHUB", "github-test");
        let registry = registry_with_scripted_oauth(&config, &oauth, http.clone()).unwrap();
        assert!(
            registry
                .binding_apps()
                .iter()
                .any(|app| app.provider.as_str() == "github")
        );
        for present in [
            "INTEGRATION_GOOGLE_MCP_CLIENT_ID",
            "INTEGRATION_GOOGLE_MCP_CLIENT_SECRET",
        ] {
            let error = IntegrationOAuthConfig::from_lookup(|key| {
                (key == present).then(|| "synthetic-secret".into())
            })
            .unwrap_err()
            .to_string();
            assert!(
                error.contains("INTEGRATION_GOOGLE_MCP_CLIENT_ID")
                    && error.contains("INTEGRATION_GOOGLE_MCP_CLIENT_SECRET")
            );
            assert!(!error.contains("synthetic-secret"));
        }
        let oauth = oauth_pair(GOOGLE_MCP_PREFIX, "agent-client");
        let registry = registry_with_scripted_oauth(&config, &oauth, http).unwrap();
        let read = AppId::parse("gmail_mcp-read_only").unwrap();
        let draft = AppId::parse("gmail_mcp-reply_draft").unwrap();
        assert_ne!(
            registry.policy(&read).unwrap(),
            registry.policy(&draft).unwrap()
        );
        assert!(
            registry
                .manifest(&read)
                .unwrap()
                .mcp
                .as_ref()
                .unwrap()
                .tool("create_draft")
                .is_err()
        );
        assert!(
            registry
                .manifest(&draft)
                .unwrap()
                .mcp
                .as_ref()
                .unwrap()
                .tool("create_draft")
                .unwrap()
                .approval_required()
        );
        let source =
            FirstPartyManifestSource::from_manifests(builtin_manifests().unwrap().to_vec())
                .unwrap();
        let entries = source.list_entries().await.unwrap();
        for app in [read, draft] {
            let entry = entries
                .iter()
                .find(|entry| entry.entry_id == app.as_str())
                .unwrap();
            assert_eq!(entry.verified_origin, GMAIL_MCP_ENDPOINT);
            assert_eq!(
                entry.install_preview.connection_kind,
                CatalogConnectionKind::Mcp
            );
            assert!(
                entry.install_preview.requires_tool_review
                    && !entry.install_preview.default_enabled
            );
        }
    }

    #[test]
    fn gmail_mcp_oauth_invalid_or_mixed_manifest_transport() {
        let manifest = builtin_manifest("gmail_mcp").unwrap();
        let base = serde_json::to_value(manifest).unwrap();
        for endpoint in [
            "https://gmailmcp.googleapis.com/mcp/v1",
            "https://gmailmcp.googleapis.com/mcp/v1self/",
            "https://gmailmcp.googleapis.com:443/mcp/v1self",
            "https://gmailmcp.googleapis.com:8443/mcp/v1self",
            "https://gmailmcp.googleapis.com/mcp/v1self?test=1",
            "https://gmailmcp.googleapis.com/mcp/v1self#test",
            "https://test@gmailmcp.googleapis.com/mcp/v1self",
            "https://gmailmcp.googleapis.com.example.test/mcp/v1self",
            "https://gmailmcp.googleapis.com/mcp/../mcp/v1self",
            "https://calendarmcp.googleapis.com/mcp/v1self",
        ] {
            let mut manifest = base.clone();
            manifest["mcp"]["endpoint"] = serde_json::json!(endpoint);
            assert!(ConnectorManifest::parse_json(&manifest.to_string()).is_err());
        }
        for (field, value) in [
            ("allowed_origins", serde_json::json!([])),
            ("path_policies", serde_json::json!([])),
            ("presets", serde_json::json!([])),
            ("transport", serde_json::json!("alternate")),
        ] {
            let mut manifest = base.clone();
            manifest[field] = value;
            assert!(ConnectorManifest::parse_json(&manifest.to_string()).is_err());
        }
        for tools in [
            serde_json::json!([]),
            serde_json::json!(["get_thread", "get_thread"]),
            serde_json::json!(["send_message"]),
        ] {
            let mut manifest = base.clone();
            manifest["mcp"]["tools"] = tools;
            assert!(ConnectorManifest::parse_json(&manifest.to_string()).is_err());
        }
    }
}
