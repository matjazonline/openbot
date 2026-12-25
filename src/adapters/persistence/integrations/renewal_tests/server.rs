use axum::{
    Form, Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use tokio::sync::{Notify, Semaphore};
#[derive(Clone)]
pub(crate) enum Reply {
    Json(Value),
    Raw(String),
    Lost,
}
pub(crate) struct Observation {
    pub grant: String,
    pub client_valid: bool,
    pub refresh_digest: [u8; 32],
    pub client_identity: Option<crate::domain::integrations::ExternalSubject>,
    pub code_digest: Option<[u8; 32]>,
    pub verifier_digest: Option<[u8; 32]>,
}
pub(crate) struct StateData {
    pub calls: AtomicUsize,
    pub identities: AtomicUsize,
    pub reply: Mutex<Reply>,
    pub status: Mutex<StatusCode>,
    pub gate: Arc<Semaphore>,
    pub observation: Mutex<Option<Observation>>,
    pub identity_profile: Mutex<Value>,
    pub identity_status: Mutex<StatusCode>,
    pub defer_identity_profile: AtomicBool,
    pub identity_bearer: Mutex<Option<secrecy::SecretString>>,
    pub identity_gate: Semaphore,
    pub hold_identity: AtomicBool,
    pub identity_entered: Notify,
    entered: Notify,
}
pub(crate) struct TokenServer {
    pub state: Arc<StateData>,
    pub url: String,
    worker: tokio::task::JoinHandle<()>,
}
impl Drop for TokenServer {
    fn drop(&mut self) {
        self.worker.abort();
    }
}
impl TokenServer {
    pub async fn new() -> Self {
        let state = Arc::new(StateData {
            calls: AtomicUsize::new(0),
            identities: AtomicUsize::new(0),
            reply: Mutex::new(Reply::Json(
                json!({"access_token":"renewed-access-sentinel","expires_in":3600,"token_type":"Bearer","scope":"read:user repo"}),
            )),
            status: Mutex::new(StatusCode::OK),
            gate: Arc::new(Semaphore::new(1)),
            observation: Mutex::new(None),
            identity_profile: Mutex::new(
                json!({"sub":"google-private","email":"vault@gmail.com","email_verified":true,"id":"github-private","login":"fixture-user"}),
            ),
            identity_bearer: Mutex::new(None),
            identity_status: Mutex::new(StatusCode::OK),
            defer_identity_profile: AtomicBool::new(false),
            identity_gate: Semaphore::new(0),
            hold_identity: AtomicBool::new(false),
            identity_entered: Notify::new(),
            entered: Notify::new(),
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/token", listener.local_addr().unwrap());
        let app = Router::new()
            .route("/token", post(token))
            .route("/identity", get(identity))
            .with_state(state.clone());
        let worker = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self { state, url, worker }
    }
    pub async fn wait_calls(&self, expected: usize) {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                let notified = self.state.entered.notified();
                if self.calls() >= expected {
                    break;
                }
                notified.await;
            }
        })
        .await
        .unwrap();
    }
    pub fn calls(&self) -> usize {
        self.state.calls.load(Ordering::SeqCst)
    }
    pub fn reusable_http_entry(&self) -> crate::application::integrations::registry::Registration {
        use crate::adapters::integrations::oauth_engine::{
            OAuthClientCredentials, OAuthHttpClient, manifest_registration,
        };
        use crate::domain::integrations::ExternalSubject;
        manifest_registration(
            &reusable_http_manifest(),
            Some(OAuthClientCredentials {
                client_id: ExternalSubject::parse("github-client-fixture").unwrap(),
                client_secret: secrecy::SecretString::from("client-secret-sentinel"),
                redirect_url: url::Url::parse("http://localhost/auth/integrations/github/callback")
                    .unwrap(),
            }),
            Arc::new(OAuthHttpClient::scripted(
                self.url.clone(),
                Some(self.url.replace("/token", "/identity")),
            )),
        )
        .unwrap()
    }
}

pub(crate) fn reusable_http_manifest()
-> crate::application::integrations::manifests::ConnectorManifest {
    use crate::application::integrations::manifests::builtin_manifest;
    let mut manifest = builtin_manifest("github").unwrap();
    // Scripted installation exercises GitHub's HTTP policy with reusable refresh.
    manifest.oauth.as_mut().unwrap().require_refresh_token = true;
    manifest
}

pub(crate) fn reusable_http_payload(
    subject: &str,
    access: &str,
    expires_at: chrono::DateTime<chrono::Utc>,
    generation: i64,
) -> secrecy::SecretString {
    secrecy::SecretString::from(
        json!({
            "subject": subject,
            "client": "github-client-fixture",
            "account_label": "fixture-user",
            "scopes": ["read:user", "repo"],
            "refresh_token": "refresh-sentinel",
            "access_token": access,
            "expires_at": expires_at,
            "generation": generation,
            "refresh_retry_at": null,
        })
        .to_string(),
    )
}
async fn token(
    State(state): State<Arc<StateData>>,
    Form(form): Form<BTreeMap<String, String>>,
) -> Response {
    *state.observation.lock().unwrap() = Some(Observation {
        client_identity: form
            .get("client_id")
            .and_then(|value| crate::domain::integrations::ExternalSubject::parse(value).ok()),
        code_digest: form
            .get("code")
            .map(|value| Sha256::digest(value.as_bytes()).into()),
        verifier_digest: form
            .get("code_verifier")
            .map(|value| Sha256::digest(value.as_bytes()).into()),
        grant: form.get("grant_type").cloned().unwrap_or_default(),
        client_valid: form.get("client_id").is_some_and(|s| {
            matches!(
                s.as_str(),
                "google-client-fixture" | "github-client-fixture" | "strict-client"
            )
        }) && form
            .get("client_secret")
            .is_none_or(|s| s == "client-secret-sentinel"),
        refresh_digest: Sha256::digest(
            form.get("refresh_token")
                .map(String::as_bytes)
                .unwrap_or_default(),
        )
        .into(),
    });
    state.calls.fetch_add(1, Ordering::SeqCst);
    state.entered.notify_one();
    let held = state.gate.acquire().await.unwrap();
    drop(held);
    let status = *state.status.lock().unwrap();
    let reply = state.reply.lock().unwrap().clone();
    match reply {
        Reply::Json(value) => (status, Json(value)).into_response(),
        Reply::Raw(value) => {
            (status, [("Content-Type", "application/json")], value).into_response()
        }
        Reply::Lost => Response::new(axum::body::Body::from_stream(futures::stream::once(
            async {
                Err::<String, _>(std::io::Error::new(
                    std::io::ErrorKind::ConnectionReset,
                    "scripted response lost",
                ))
            },
        ))),
    }
}

async fn identity(State(state): State<Arc<StateData>>, headers: HeaderMap) -> Response {
    use secrecy::ExposeSecret;
    if state
        .identity_bearer
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|expected| {
            headers
                .get("authorization")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.strip_prefix("Bearer "))
                != Some(expected.expose_secret())
        })
    {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let immediate = (!state.defer_identity_profile.load(Ordering::SeqCst))
        .then(|| state.identity_profile.lock().unwrap().clone());
    let hold = state.hold_identity.load(Ordering::SeqCst);
    state.identities.fetch_add(1, Ordering::SeqCst);
    state.identity_entered.notify_one();
    if hold {
        state.identity_gate.acquire().await.unwrap().forget();
    }
    let profile = immediate.unwrap_or_else(|| state.identity_profile.lock().unwrap().clone());
    let status = *state.identity_status.lock().unwrap();
    (status, Json(profile)).into_response()
}
