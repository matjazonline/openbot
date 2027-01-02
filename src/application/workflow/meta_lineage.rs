//! The transport and recovery paths use the same original command commitment.

use crate::{
    app_error::{AppError, AppResult},
    application::services::mcp_client::McpSessionBudget,
};
use serde_json::Value;

pub(crate) const RESERVE_PLAN: &str = "reserve_variant_plan";
pub(crate) const RESERVATION_INTENT: &str = "openbot/variant-plan-intent-v1";
const MAX_PLAN_BYTES: usize = 60 * 1024;

pub(crate) fn reservation_digest(arguments: &Value) -> AppResult<String> {
    let plan = arguments
        .get("plan")
        .filter(|plan| plan.is_object())
        .ok_or_else(|| AppError::BadRequest("Missing Meta variant reservation plan".into()))?;
    if !serde_json::to_vec(plan).is_ok_and(|bytes| bytes.len() <= MAX_PLAN_BYTES) {
        return Err(invalid());
    }
    let canonical = super::canonical::canonical(plan, 64 * 1024)?;
    super::canonical::digest(&canonical)
}
pub(crate) const LOOKUP_PLAN: &str = "get_lineage_receipt";

pub(crate) fn lookup_arguments(original: &Value) -> AppResult<Value> {
    let key = original
        .get("client_key")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    let id = original
        .pointer("/plan/idea_id")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    if key != format!("variant-plan:v1:{id}") || uuid(id).is_none() {
        return Err(invalid());
    }
    Ok(
        serde_json::json!({"kind":"variant_plan","client_key":key,"intent_digest":reservation_digest(original)?}),
    )
}

fn invalid() -> AppError {
    AppError::BadRequest("Invalid native Meta variant reservation evidence".into())
}

fn uuid(id: &str) -> Option<uuid::Uuid> {
    uuid::Uuid::parse_str(id).ok().filter(|id| !id.is_nil())
}

pub(crate) fn verify_reservation(
    original: &Value,
    request_key: &str,
    result: &Value,
) -> AppResult<()> {
    let lookup = lookup_arguments(original)?;
    let receipt = &result["structuredContent"]["data"];
    let id = receipt["id"].as_str().and_then(uuid);
    if id.is_none()
        || result["isError"] != false
        || result["structuredContent"]["untrusted_data"] != true
        || receipt["request_key"] != request_key
        || receipt["client_key"] != lookup["client_key"]
        || receipt["intent_digest"] != lookup["intent_digest"]
        || receipt["idea_id"] != original["plan"]["idea_id"]
        || receipt["idea_revision"] != original["plan"]["expected_idea_revision"]
    {
        return Err(invalid());
    }
    let expected = original["plan"]["slots"]
        .as_array()
        .filter(|slots| slots.len() == 5)
        .ok_or_else(invalid)?;
    let observed = receipt["slots"]
        .as_array()
        .filter(|slots| slots.len() == 5)
        .ok_or_else(invalid)?;
    for (index, (expected, observed)) in expected.iter().zip(observed).enumerate() {
        if expected.is_null() && observed.is_null() && index >= 3 {
            continue;
        }
        let key = format!(
            "variant:v1:{}:{}",
            receipt["idea_id"].as_str().ok_or_else(invalid)?,
            index + 1
        );
        let variant = expected
            .get("variant")
            .filter(|variant| variant.is_object())
            .ok_or_else(invalid)?;
        let canonical = super::canonical::canonical(variant, McpSessionBudget::MAX_ARGUMENT_BYTES)?;
        if expected["client_key"] != key
            || observed["client_key"] != key
            || observed["variant_digest"] != super::canonical::digest(&canonical)?
        {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(crate) const CREATE_SLOT: &str = "create_variant";

pub(crate) fn supports(operation: &str, arguments: &Value) -> bool {
    match operation {
        RESERVE_PLAN => true,
        CREATE_SLOT => ordinal_lookup(arguments).is_ok(),
        _ => false,
    }
}

pub(crate) fn original_lookup(operation: &str, arguments: &Value) -> AppResult<Value> {
    match operation {
        RESERVE_PLAN => lookup_arguments(arguments),
        CREATE_SLOT => ordinal_lookup(arguments),
        _ => Err(invalid()),
    }
}

fn ordinal_lookup(original: &Value) -> AppResult<Value> {
    let string = |field: &str| original[field].as_str().ok_or_else(invalid);
    let idea = string("idea_id")?;
    let key = string("client_key")?;
    let plan = &original["plan"];
    let ordinal = plan["ordinal"]
        .as_u64()
        .filter(|n| (1..=5).contains(n))
        .ok_or_else(invalid)?;
    if uuid(idea).is_none()
        || plan["id"].as_str().and_then(uuid).is_none()
        || key != format!("variant:v1:{idea}:{ordinal}")
        || !original["variant"].is_object()
    {
        return Err(invalid());
    }
    let creative =
        super::canonical::canonical(&original["variant"], McpSessionBudget::MAX_ARGUMENT_BYTES)?;
    Ok(
        serde_json::json!({"kind":"variant","client_key":key,"variant_digest":super::canonical::digest(&creative)?}),
    )
}

pub(crate) fn verify_original(
    operation: &str,
    original: &Value,
    request_key: &str,
    result: &Value,
) -> AppResult<()> {
    if operation == RESERVE_PLAN {
        return verify_reservation(original, request_key, result);
    }
    let lookup = original_lookup(operation, original)?;
    let receipt = &result["structuredContent"]["data"];
    if result["isError"] != false
        || result["structuredContent"]["untrusted_data"] != true
        || receipt["id"].as_str().and_then(uuid).is_none()
        || receipt["request_key"] != request_key
        || receipt["client_key"] != lookup["client_key"]
        || receipt["variant_digest"] != lookup["variant_digest"]
        || receipt["idea_id"] != original["idea_id"]
        || receipt["plan_id"] != original["plan"]["id"]
        || receipt["ordinal"] != original["plan"]["ordinal"]
    {
        return Err(invalid());
    }
    Ok(())
}

pub(crate) fn observed_write(
    operation: &str,
    original: &Value,
    request_key: &str,
    result: &Value,
) -> bool {
    if operation == RESERVE_PLAN {
        return verify_reservation(original, request_key, result).is_ok();
    }
    let variant = &result["structuredContent"]["data"];
    result["isError"] == false
        && result["structuredContent"]["untrusted_data"] == true
        && variant["id"].as_str().and_then(uuid).is_some()
        && variant["idea_id"] == original["idea_id"]
        && variant["status"] == "ready"
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn original_variant_plan_binds_every_slot_and_wire_alias() {
        let idea = uuid::Uuid::from_u128(17);
        let slots: Vec<_>=(1..=5).map(|ordinal| {
            if ordinal>3 {return Value::Null;}
            json!({"client_key":format!("variant:v1:{idea}:{ordinal}"),"variant":{"copy":format!("Test slot {ordinal}")}})
        }).collect();
        let original = json!({"client_key":format!("variant-plan:v1:{idea}"),"plan":{"idea_id":idea,"expected_idea_revision":4,"slots":slots}});
        let commitments: Vec<_>=slots.iter().map(|slot| {
            if slot.is_null() { return Value::Null; }
            json!({"client_key":slot["client_key"],"variant_digest":super::super::canonical::digest(&slot["variant"]).unwrap()})
        }).collect();
        let valid = json!({"isError":false,"structuredContent":{"untrusted_data":true,"data":{
            "id":uuid::Uuid::from_u128(18),"idea_id":idea,"idea_revision":4,"client_key":original["client_key"],
            "intent_digest":reservation_digest(&original).unwrap(),"request_key":"wire-alias","slots":commitments}}});
        verify_reservation(&original, "wire-alias", &valid).unwrap();
        assert!(verify_reservation(&original, "other-alias", &valid).is_err());
        let mut partial = valid.clone();
        partial["structuredContent"]["data"]["slots"][1] = Value::Null;
        assert!(verify_reservation(&original, "wire-alias", &partial).is_err());
        let mut swapped = valid;
        swapped["structuredContent"]["data"]["slots"]
            .as_array_mut()
            .unwrap()
            .swap(0, 1);
        assert!(verify_reservation(&original, "wire-alias", &swapped).is_err());
    }

    #[test]
    fn original_variant_plan_refuses_first_utf8_byte_over_its_limit() {
        let empty = json!({"copy":""});
        let allowance = MAX_PLAN_BYTES - serde_json::to_vec(&empty).unwrap().len();
        let exact = format!("{}{}", "á".repeat(allowance / 2), "a".repeat(allowance % 2));
        let input = json!({"plan":{"copy":exact}});
        assert_eq!(
            serde_json::to_vec(&input["plan"]).unwrap().len(),
            MAX_PLAN_BYTES
        );
        assert!(reservation_digest(&input).is_ok());
        let expanded = json!({"plan":{"copy":format!("{exact}a")}});
        assert!(reservation_digest(&expanded).is_err());
    }
}
