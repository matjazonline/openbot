//! The native filing request and its exact original attempt receipt.
use crate::app_error::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub(crate) const FILE: &str = "propose_publish_variant";
pub(crate) const LOOKUP: &str = "get_publication_attempt";
pub(crate) const METADATA: &str = "openbot/meta-publication-attempt-v1";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Attempt {
    pub(crate) entry: Uuid,
    pub(crate) digest: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedAttempt {
    pub(crate) attempt: Attempt,
    pub(crate) predecessor: Option<Attempt>,
}

pub(crate) fn expected_store(arguments: &Value) -> AppResult<Uuid> {
    arguments["expected_store"]
        .as_str()
        .and_then(|store| Uuid::parse_str(store).ok())
        .filter(|store| !store.is_nil())
        .ok_or_else(invalid)
}

pub(crate) fn scoped_variant(arguments: &Value, author_key: Option<&str>) -> AppResult<Uuid> {
    let variant = arguments["variant_id"]
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
        .filter(|id| !id.is_nil())
        .ok_or_else(invalid)?;
    let key = format!("publish:v1:{variant}");
    if arguments["client_key"] != key || author_key != Some(key.as_str()) {
        return Err(invalid());
    }
    Ok(variant)
}

pub(crate) fn is_provider_key(key: &str) -> bool {
    key.strip_prefix("openbot-write:v1:").is_some_and(|digest| {
        digest.len() == 64
            && digest
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

pub(crate) fn attempt(entry: Uuid, arguments: &Value) -> AppResult<Attempt> {
    let normalized = super::canonical::canonical(arguments, 16 * 1024)?;
    let payload = serde_json::to_vec(&normalized).map_err(|_| invalid())?;
    let mut sha = Sha256::new();
    sha.update(b"meta-proposal-command-v1\0");
    sha.update(payload);
    Ok(Attempt {
        entry,
        digest: format!("{:x}", sha.finalize()),
    })
}

pub(crate) fn lookup_arguments(store: Uuid, variant: Uuid, attempt: &Attempt) -> Value {
    json!({"expected_store":store,"variant_id":variant,"attempt":attempt})
}

pub(crate) fn verify(
    store: Uuid,
    variant: Uuid,
    attempt: &Attempt,
    provider_key: &str,
    result: &Value,
) -> AppResult<&'static str> {
    let data = &result["structuredContent"]["data"];
    let key = format!("publish:v1:{variant}");
    if !is_provider_key(provider_key)
        || result["isError"] != false
        || result["structuredContent"]["untrusted_data"] != true
        || data["store_id"] != json!(store)
        || data["workflow_attempt"]
            != json!({"store_id":store,"variant_id":variant,"client_key":key,
            "request_key":provider_key,"entry":attempt.entry,"digest":attempt.digest})
    {
        return Err(invalid());
    }
    match data["state"].as_str() {
        Some("deferred")
            if data["reason"] == "first_publication_pending" && data["id"].is_null() =>
        {
            Ok("deferred")
        }
        Some(
            "pending_approval" | "approved" | "rejected" | "expired" | "executing" | "succeeded"
            | "failed" | "uncertain" | "cancelled" | "shadowed",
        ) if data["id"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
            .is_some_and(|id| !id.is_nil()) =>
        {
            Ok("filed")
        }
        _ => Err(invalid()),
    }
}

fn invalid() -> AppError {
    AppError::BadRequest("Invalid native Meta publication attempt".into())
}
