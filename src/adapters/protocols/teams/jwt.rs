//! Microsoft Bot Framework bearer JWT verifier backed by cached OpenID metadata + JWKS.
//!
//! All metadata and JWKS fetches travel exclusively through [`ChatHttpClient`] (`guarded_http`).
//! Enforces RS256 signature verification, `iss` allowlist, `aud` == Bot App ID, `exp`, and `nbf`.

use std::{collections::BTreeMap, sync::Arc, time::Instant};

use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use serde::Deserialize;
use tokio::sync::{Mutex, RwLock};

use super::config::{TeamsAppConfig, split_url_origin_and_path};
use crate::{
    adapters::protocols::chat_kit::{ChatHttpClient, ChatHttpRequest},
    application::workflow::http::HttpMethod,
};

const CLOCK_SKEW_LEEWAY_SECS: i64 = 60;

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
    fetched_at: Option<Instant>,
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

    async fn resolve_decoding_key(&self, kid: &str) -> Result<DecodingKey, TeamsJwtError> {
        let now = Instant::now();
        {
            let guard = self.cache.read().await;
            let fresh = guard
                .fetched_at
                .is_some_and(|at| now.saturating_duration_since(at) < self.config.jwks_cache_ttl);
            if fresh
                && let Some(jwks) = &guard.jwks
                && let Some(jwk) = jwks.find(kid)
            {
                return DecodingKey::from_jwk(jwk)
                    .map_err(|err| TeamsJwtError::InvalidSignatureOrClaims(err.to_string()));
            }
        }

        // Single-flight refresh guarded by cooldown on unknown `kid`s.
        let _refresh_guard = self.refresh_lock.lock().await;
        let now = Instant::now();
        {
            let guard = self.cache.read().await;
            let fresh = guard
                .fetched_at
                .is_some_and(|at| now.saturating_duration_since(at) < self.config.jwks_cache_ttl);
            if fresh
                && let Some(jwks) = &guard.jwks
                && let Some(jwk) = jwks.find(kid)
            {
                return DecodingKey::from_jwk(jwk)
                    .map_err(|err| TeamsJwtError::InvalidSignatureOrClaims(err.to_string()));
            }
            // If we just fetched within cooldown and still don't have this `kid`, reject without
            // re-fetching so attackers sending random `kid` values cannot hammer the OpenID host.
            if let Some(fetched_at) = guard.fetched_at
                && now.saturating_duration_since(fetched_at) < self.config.jwks_refresh_cooldown
            {
                return Err(TeamsJwtError::UnknownKeyId);
            }
        }

        let jwks = self.fetch_jwks().await?;
        let key_result = match jwks.find(kid) {
            Some(jwk) => DecodingKey::from_jwk(jwk)
                .map_err(|err| TeamsJwtError::InvalidSignatureOrClaims(err.to_string())),
            None => Err(TeamsJwtError::UnknownKeyId),
        };

        let mut write_guard = self.cache.write().await;
        write_guard.jwks = Some(jwks);
        write_guard.fetched_at = Some(Instant::now());
        key_result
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
