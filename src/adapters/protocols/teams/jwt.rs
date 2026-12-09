//! Microsoft Bot Framework bearer JWT verifier backed by cached OpenID metadata + JWKS.
//!
//! All metadata and JWKS fetches travel exclusively through [`ChatHttpClient`] (`guarded_http`).
//! Enforces RS256 signature verification, `iss` allowlist, `aud` == Bot App ID, `exp`, and `nbf`.

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use serde::Deserialize;
use tokio::sync::{Mutex, RwLock};

use super::config::{TeamsAppConfig, split_url_origin_and_path};
use crate::{
    adapters::protocols::chat_kit::{ChatHttpClient, ChatHttpRequest},
    application::workflow::http::HttpMethod,
};

const CLOCK_SKEW_LEEWAY_SECS: i64 = 60;
/// How long past its TTL the last good key set keeps verifying tokens while refreshes fail.
/// Bot Framework publishes new keys well before it signs with them, so a day-old set still
/// verifies current tokens.
const STALE_JWKS_GRACE: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamsJwtError {
    MissingBearerToken,
    MalformedHeader,
    UnsupportedAlgorithm,
    MissingKeyId,
    UnknownKeyId,
    JwksFetchFailed(String),
    InvalidSignatureOrClaims(String),
}

impl TeamsJwtError {
    /// The signing keys could not be obtained: a dependency outage, not a bad token. Callers
    /// answer it with a retryable status so Teams redelivers instead of dropping the activity.
    pub const fn is_unavailable(&self) -> bool {
        matches!(self, Self::JwksFetchFailed(_))
    }

    pub const fn reason(&self) -> &'static str {
        match self {
            Self::MissingBearerToken => "missing_bearer_token",
            Self::MalformedHeader => "invalid_jwt_header",
            Self::UnsupportedAlgorithm => "unsupported_jwt_alg",
            Self::MissingKeyId => "missing_jwt_kid",
            Self::UnknownKeyId => "unknown_jwt_kid",
            Self::JwksFetchFailed(_) => "jwks_unavailable",
            Self::InvalidSignatureOrClaims(_) => "invalid_jwt",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct TeamsJwtClaims {
    pub iss: String,
    pub aud: String,
    pub exp: i64,
    #[serde(default)]
    pub nbf: Option<i64>,
    #[serde(default)]
    pub serviceurl: Option<String>,
}

#[derive(Debug, Deserialize)]
struct OpenIdMetadata {
    jwks_uri: String,
}

#[derive(Default)]
struct CachedJwks {
    jwks: Option<JwkSet>,
    /// When `jwks` was last fetched successfully.
    fetched_at: Option<Instant>,
    /// When a fetch was last attempted, successful or not; starts the refresh cooldown.
    attempted_at: Option<Instant>,
}

/// Verifies inbound Microsoft Bot Framework bearer JWTs using cached OpenID + JWKS keys with
/// single-flight refresh and rate-limited unknown-`kid` misses.
#[derive(Clone)]
pub struct TeamsJwtVerifier {
    http: ChatHttpClient,
    config: Arc<TeamsAppConfig>,
    cache: Arc<RwLock<CachedJwks>>,
    refresh_lock: Arc<Mutex<()>>,
}

impl TeamsJwtVerifier {
    pub fn new(http: ChatHttpClient, config: Arc<TeamsAppConfig>) -> Self {
        Self {
            http,
            config,
            cache: Arc::new(RwLock::new(CachedJwks::default())),
            refresh_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Verifies `Authorization: Bearer <token>` against cached Microsoft OpenID + JWKS keys.
    ///
    /// When `expected_audience` is `Some(app_id)`, `aud` is validated immediately during JWT
    /// decoding. When `None` (per-installation app ID mode), signature, `iss`, `exp`, and `nbf`
    /// are still strictly verified here before any payload parsing or DB lookup, and the caller
    /// MUST subsequently match `claims.aud` against the pinned installation's `app_id`.
    pub async fn verify_authorization_header(
        &self,
        auth_header: Option<&str>,
        expected_audience: Option<&str>,
        now_unix: i64,
    ) -> Result<TeamsJwtClaims, TeamsJwtError> {
        let token = extract_bearer_token(auth_header).ok_or(TeamsJwtError::MissingBearerToken)?;
        let header = decode_header(token).map_err(|_| TeamsJwtError::MalformedHeader)?;
        if header.alg != Algorithm::RS256 {
            return Err(TeamsJwtError::UnsupportedAlgorithm);
        }
        let kid = header.kid.as_deref().ok_or(TeamsJwtError::MissingKeyId)?;

        let decoding_key = self.resolve_decoding_key(kid).await?;

        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_issuer(&self.config.allowed_issuers);
        validation.validate_exp = true;
        validation.validate_nbf = true;
        validation.leeway = CLOCK_SKEW_LEEWAY_SECS as u64;
        if let Some(aud) = expected_audience {
            validation.set_audience(&[aud]);
        } else {
            validation.validate_aud = false;
        }

        let token_data = decode::<TeamsJwtClaims>(token, &decoding_key, &validation)
            .map_err(|err| TeamsJwtError::InvalidSignatureOrClaims(err.to_string()))?;
        let claims = token_data.claims;

        // Deterministic explicit time checks against `now_unix` in addition to jsonwebtoken's
        // wall-clock checks so tests controlling `now` exercise exact `exp` and `nbf` gates.
        if claims.exp + CLOCK_SKEW_LEEWAY_SECS < now_unix {
            return Err(TeamsJwtError::InvalidSignatureOrClaims(
                "JWT expired".into(),
            ));
        }
        if let Some(nbf) = claims.nbf
            && nbf - CLOCK_SKEW_LEEWAY_SECS > now_unix
        {
            return Err(TeamsJwtError::InvalidSignatureOrClaims(
                "JWT not yet valid".into(),
            ));
        }
        if claims.aud.trim().is_empty() {
            return Err(TeamsJwtError::InvalidSignatureOrClaims(
                "JWT audience missing".into(),
            ));
        }

        Ok(claims)
    }

    /// Resolves the signing key for `kid` from the cached key set, refreshing it at most once per
    /// cooldown.
    ///
    /// A refresh that fails keeps serving the last good key set for [`STALE_JWKS_GRACE`] past its
    /// TTL, so a short outage of the Bot Framework key host does not reject every activity. Every
    /// attempt, failed or not, starts the cooldown, so neither concurrent requests nor random
    /// unknown `kid`s each start a new fetch (finding 01 #8).
    async fn resolve_decoding_key(&self, kid: &str) -> Result<DecodingKey, TeamsJwtError> {
        if let Some(key) = self.fresh_key(kid).await? {
            return Ok(key);
        }

        let _refresh_guard = self.refresh_lock.lock().await;
        if let Some(key) = self.fresh_key(kid).await? {
            return Ok(key);
        }
        {
            let guard = self.cache.read().await;
            if guard.attempted_at.is_some_and(|at| {
                Instant::now().saturating_duration_since(at) < self.config.jwks_refresh_cooldown
            }) {
                // Refreshed (or tried to) moments ago: answer from what is held, without a fetch.
                return self.held_key(&guard, kid);
            }
        }

        let fetched = self.fetch_jwks().await;
        let mut guard = self.cache.write().await;
        let now = Instant::now();
        guard.attempted_at = Some(now);
        match fetched {
            Ok(jwks) => {
                guard.jwks = Some(jwks);
                guard.fetched_at = Some(now);
                self.held_key(&guard, kid)
            }
            Err(error) if self.usable(&guard) => {
                tracing::warn!(
                    reason = error.reason(),
                    "Teams JWKS refresh failed; serving the last good key set"
                );
                self.held_key(&guard, kid)
            }
            Err(error) => Err(error),
        }
    }

    /// The key for `kid` when the cached key set is within its TTL; `None` asks for a refresh.
    async fn fresh_key(&self, kid: &str) -> Result<Option<DecodingKey>, TeamsJwtError> {
        let guard = self.cache.read().await;
        let fresh = guard.fetched_at.is_some_and(|at| {
            Instant::now().saturating_duration_since(at) < self.config.jwks_cache_ttl
        });
        match (fresh, guard.jwks.as_ref().and_then(|jwks| jwks.find(kid))) {
            (true, Some(jwk)) => DecodingKey::from_jwk(jwk)
                .map(Some)
                .map_err(|err| TeamsJwtError::InvalidSignatureOrClaims(err.to_string())),
            _ => Ok(None),
        }
    }

    /// Whether the held key set may still be used: fresh, or stale within the grace period.
    fn usable(&self, cache: &CachedJwks) -> bool {
        cache.jwks.is_some()
            && cache.fetched_at.is_some_and(|at| {
                Instant::now().saturating_duration_since(at)
                    < self.config.jwks_cache_ttl + STALE_JWKS_GRACE
            })
    }

    /// Looks `kid` up in the held key set. Without a usable key set the keys are unavailable,
    /// which is the provider's outage rather than the caller's fault.
    fn held_key(&self, cache: &CachedJwks, kid: &str) -> Result<DecodingKey, TeamsJwtError> {
        if !self.usable(cache) {
            return Err(TeamsJwtError::JwksFetchFailed(
                "No usable Bot Framework key set; refresh is cooling down".into(),
            ));
        }
        match cache.jwks.as_ref().and_then(|jwks| jwks.find(kid)) {
            Some(jwk) => DecodingKey::from_jwk(jwk)
                .map_err(|err| TeamsJwtError::InvalidSignatureOrClaims(err.to_string())),
            None => Err(TeamsJwtError::UnknownKeyId),
        }
    }

    async fn fetch_jwks(&self) -> Result<JwkSet, TeamsJwtError> {
        let (oid_origin, oid_path) = split_url_origin_and_path(&self.config.openid_config_url)
            .map_err(TeamsJwtError::JwksFetchFailed)?;
        let oid_resp = self
            .http
            .send(ChatHttpRequest {
                origin: oid_origin,
                method: HttpMethod::Get,
                path: oid_path,
                headers: BTreeMap::new(),
                bearer_token: None,
                json_body: None,
            })
            .await
            .map_err(|err| TeamsJwtError::JwksFetchFailed(format!("{err:?}")))?;
        let metadata: OpenIdMetadata = oid_resp
            .json()
            .map_err(|err| TeamsJwtError::JwksFetchFailed(format!("Invalid OpenID JSON: {err}")))?;

        let validated_jwks_uri = self
            .config
            .validate_jwks_uri(&metadata.jwks_uri)
            .map_err(TeamsJwtError::JwksFetchFailed)?;
        let (jwks_origin, jwks_path) = split_url_origin_and_path(&validated_jwks_uri)
            .map_err(TeamsJwtError::JwksFetchFailed)?;
        let jwks_resp = self
            .http
            .send(ChatHttpRequest {
                origin: jwks_origin,
                method: HttpMethod::Get,
                path: jwks_path,
                headers: BTreeMap::new(),
                bearer_token: None,
                json_body: None,
            })
            .await
            .map_err(|err| TeamsJwtError::JwksFetchFailed(format!("{err:?}")))?;
        jwks_resp
            .json::<JwkSet>()
            .map_err(|err| TeamsJwtError::JwksFetchFailed(format!("Invalid JWKS JSON: {err}")))
    }
}

fn extract_bearer_token(header: Option<&str>) -> Option<&str> {
    let raw = header?.trim();
    let (scheme, token) = raw.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    if token.is_empty() { None } else { Some(token) }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc as StdArc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    use axum::{
        Json, Router, extract::State, http::StatusCode, response::IntoResponse, routing::get,
    };
    use serde_json::json;

    use super::*;
    use crate::adapters::guarded_http::HttpDestinationPolicy;

    const KID: &str = "test-kid";

    #[derive(Clone)]
    struct KeyHost {
        base: StdArc<std::sync::Mutex<String>>,
        failing: StdArc<AtomicBool>,
        fetches: StdArc<AtomicUsize>,
    }

    async fn openid(State(host): State<KeyHost>) -> impl IntoResponse {
        host.fetches.fetch_add(1, Ordering::SeqCst);
        if host.failing.load(Ordering::SeqCst) {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        let base = host.base.lock().unwrap().clone();
        Json(json!({ "jwks_uri": format!("{base}/keys") })).into_response()
    }

    async fn keys() -> impl IntoResponse {
        Json(json!({ "keys": [{
            "kty": "RSA", "kid": KID, "use": "sig", "alg": "RS256",
            "n": "sXchDaQebHnPiGvyDOAT4saGEUetSyo9MKLOoWFsueri23bOdgWp4Dy1WlUzewbgBHod5pcM9H95GQRV3JDXboIRROSBigeC5yjU1hGzHHyXss8UDprecbAYxknTcQkhslANGRUZmdTOQ5qTRsLAt6BTYuyvVRdhS8exSZEy_c4gs_7svlJJQ4H9_NxsiIoLwAEk7-Q3UXERGYw_75IDrGA84-lA_-Ct4eTlXHBIY2EaV7t7LjJaynVJCpkv4LKjTTAumiGUIuQhrNhZLuF_RJLqHpM2kgWFLU7-VTdL1VbC2tejvcI2BlMkEpk1BzBZI0KQB0GaDWFLN-aEAw3vRw",
            "e": "AQAB",
        }]}))
    }

    async fn verifier(ttl: Duration, cooldown: Duration) -> (TeamsJwtVerifier, KeyHost) {
        let host = KeyHost {
            base: StdArc::new(std::sync::Mutex::new(String::new())),
            failing: StdArc::new(AtomicBool::new(false)),
            fetches: StdArc::new(AtomicUsize::new(0)),
        };
        let app = Router::new()
            .route("/openid", get(openid))
            .route("/keys", get(keys))
            .with_state(host.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        *host.base.lock().unwrap() = base.clone();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let mut config = TeamsAppConfig::for_test(
            Some("app".into()),
            None,
            format!("{base}/openid"),
            format!("{base}/token"),
            vec!["127.0.0.1".into()],
            vec!["https://api.botframework.com".into()],
            true,
        );
        config.jwks_cache_ttl = ttl;
        config.jwks_refresh_cooldown = cooldown;
        let http = ChatHttpClient::new(HttpDestinationPolicy::new([base]).unwrap());
        (TeamsJwtVerifier::new(http, Arc::new(config)), host)
    }

    #[tokio::test]
    async fn teams_jwks_serves_the_last_good_keys_when_a_refresh_fails() {
        // A zero TTL makes every lookup ask for a refresh.
        let (verifier, host) = verifier(Duration::ZERO, Duration::ZERO).await;
        assert!(verifier.resolve_decoding_key(KID).await.is_ok());
        host.failing.store(true, Ordering::SeqCst);

        let stale = verifier.resolve_decoding_key(KID).await;

        assert!(
            stale.is_ok(),
            "stale keys must keep verifying: {:?}",
            stale.err()
        );
        assert_eq!(
            host.fetches.load(Ordering::SeqCst),
            2,
            "the refresh was attempted"
        );
        assert_eq!(
            verifier.resolve_decoding_key("other-kid").await.err(),
            Some(TeamsJwtError::UnknownKeyId)
        );
    }

    #[tokio::test]
    async fn teams_jwks_failed_refresh_starts_the_cooldown_and_reports_unavailable() {
        let (verifier, host) = verifier(Duration::from_secs(60), Duration::from_secs(30)).await;
        host.failing.store(true, Ordering::SeqCst);

        let first = verifier.resolve_decoding_key(KID).await.err().unwrap();
        let second = verifier
            .resolve_decoding_key("random-kid")
            .await
            .err()
            .unwrap();

        assert!(first.is_unavailable() && second.is_unavailable());
        assert_eq!(
            host.fetches.load(Ordering::SeqCst),
            1,
            "a failure inside the cooldown must not start another fetch"
        );
        assert!(!TeamsJwtError::UnknownKeyId.is_unavailable());
    }
}
