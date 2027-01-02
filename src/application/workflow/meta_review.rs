//! Recognize a published W4 review by its scheduled schema and reviewed native tool contracts.
use super::{RelatedAssociation, WorkflowActor};
use super::{publication::PublishedBundle, triggers::ScheduleTriggerInput};
use crate::{
    app_error::{AppError, AppResult},
    domain::workflow::{
        BindingRevision, CompanyId, ExecutionId, ResourceName, RunId, RuntimeResourceId,
        WorkflowBindingId,
    },
};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub(crate) const ASSEMBLY_STEP: &str = "freeze_assembly";
pub(crate) const REVIEW_DECISIONS: [&str; 2] = ["analyze_set", "analyze_ad"];
pub(crate) const VERDICT_DECISIONS: [&str; 2] = ["verdict_set", "verdict_ad"];
pub(crate) const MAX_ASSEMBLY_BYTES: usize = 56 * 1024;
pub(crate) const RECEIPT_VERIFIED: &str = "openbot/metaReviewReceiptVerified";

/// Scheduled review identities come from the trusted slot, store and intent.
/// A model choice can change an intent's values without changing its identity.
pub(crate) fn verify_keys(arguments: &Value) -> AppResult<()> {
    let invalid = || {
        AppError::BadRequest("Scheduled Meta review business keys differ from its intent".into())
    };
    let witness = &arguments["review_precondition"];
    let store = uuid(&witness["authority"]["store"]).ok_or_else(invalid)?;
    let slot = witness["scheduled_for"].as_str().ok_or_else(invalid)?;
    let parsed = chrono::DateTime::parse_from_rfc3339(slot).map_err(|_| invalid())?;
    let scheduled = ScheduleTriggerInput {
        scheduled_for: parsed.to_utc(),
    };
    if scheduled.exact_value()["scheduled_for"] != slot
        || arguments["client_key"] != format!("review:v1:{store}:{slot}")
    {
        return Err(invalid());
    }
    let items = arguments["items"]
        .as_array()
        .filter(|items| (1..=3).contains(&items.len()))
        .ok_or_else(invalid)?;
    let mut keys = BTreeSet::new();
    for item in items {
        let intent = &item["intent"];
        let kind = intent["kind"].as_str().ok_or_else(invalid)?;
        let target = match kind {
            "set_ad_set_budget" => &intent["ad_set_id"],
            "duplicate_ad_set" => &intent["source_ad_set_id"],
            "set_status" => &intent["target"]["id"],
            _ => return Err(invalid()),
        };
        let target = uuid(target).ok_or_else(invalid)?;
        let key = item["client_key"].as_str().ok_or_else(invalid)?;
        if key != format!("act:v1:{target}:{kind}:{slot}") || !keys.insert(key) {
            return Err(invalid());
        }
    }
    Ok(())
}

fn uuid(value: &Value) -> Option<Uuid> {
    Uuid::parse_str(value.as_str()?)
        .ok()
        .filter(|id| !id.is_nil())
}

pub(crate) fn annotate_receipt(arguments: &Value, output: &mut Value) {
    let verified = verified_receipt(arguments, output);
    if let Some(output) = output.as_object_mut() {
        let metadata = output
            .entry("_meta")
            .or_insert_with(|| serde_json::json!({}));
        if !metadata.is_object() {
            *metadata = serde_json::json!({});
        }
        metadata[RECEIPT_VERIFIED] = Value::Bool(verified);
    }
}

fn verified_receipt(arguments: &Value, output: &Value) -> bool {
    let (Some(expected), Some(actual)) = (
        arguments["items"].as_array(),
        output["structuredContent"]["data"]["items"].as_array(),
    ) else {
        return false;
    };
    if expected.is_empty() || expected.len() != actual.len() {
        return false;
    }
    let mut ids = BTreeSet::new();
    expected.iter().zip(actual).all(|(expected, actual)| {
        let Some(key) = expected["client_key"].as_str() else {
            return false;
        };
        if actual["client_key"] != key {
            return false;
        }
        let outcome = &actual["outcome"];
        match outcome["status"].as_str() {
            Some("invalid") => outcome["code"].as_str().is_some_and(|code| {
                !code.is_empty()
                    && code.len() <= 128
                    && code.bytes().all(|byte| {
                        byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'
                    })
            }),
            Some("filed") => {
                let evaluation = &outcome["evaluation"];
                uuid(&outcome["id"]).is_some_and(|id| ids.insert(id))
                    && matches!(
                        outcome["state"].as_str(),
                        Some(
                            "pending_approval"
                                | "approved"
                                | "rejected"
                                | "expired"
                                | "executing"
                                | "succeeded"
                                | "failed"
                                | "uncertain"
                                | "cancelled"
                                | "shadowed"
                        )
                    )
                    && matches!(
                        evaluation["decision"].as_str(),
                        Some("auto_approve" | "needs_approval" | "refuse")
                    )
                    && evaluation["policy_version"]
                        == arguments["review_precondition"]["authority"]["policy_version"]
                    && evaluation["mode"] == arguments["review_precondition"]["authority"]["mode"]
                    && evaluation["reasons"].as_array().is_some_and(|reasons| {
                        reasons.len() <= 32 && reasons.iter().all(Value::is_string)
                    })
            }
            _ => false,
        }
    })
}

pub(crate) struct ReviewRerun {
    pub company: CompanyId,
    pub actor: WorkflowActor,
    pub original: RunId,
    pub assembly: ExecutionId,
    pub key: String,
}

pub(crate) struct SavedReview {
    pub binding: WorkflowBindingId,
    pub revision: BindingRevision,
    pub association: RelatedAssociation,
    pub input: Value,
    pub digest: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonical_keys_identify_the_intent_and_exact_utc_slot() {
        let mut arguments = json!({
            "client_key":"review:v1:10000000-0000-4000-8000-000000000001:2026-12-28T12:00:00.721235Z",
            "review_precondition":{
                "authority":{"store":"10000000-0000-4000-8000-000000000001"},
                "scheduled_for":"2026-12-28T12:00:00.721235Z"
            },
            "items":[
                {"client_key":"act:v1:10000000-0000-4000-8000-000000000002:set_ad_set_budget:2026-12-28T12:00:00.721235Z",
                 "intent":{"kind":"set_ad_set_budget","ad_set_id":"10000000-0000-4000-8000-000000000002",
                           "daily_budget_minor":90}},
                {"client_key":"act:v1:10000000-0000-4000-8000-000000000003:set_status:2026-12-28T12:00:00.721235Z",
                 "intent":{"kind":"set_status","target":{"id":"10000000-0000-4000-8000-000000000003"},
                           "status":"paused"}}
            ]
        });
        verify_keys(&arguments).unwrap();
        arguments["items"][0]["intent"]["daily_budget_minor"] = json!(110);
        arguments["items"][1]["intent"]["status"] = json!("active");
        verify_keys(&arguments).unwrap();
        arguments["items"][0]["client_key"] = json!(
            "act:v1:10000000-0000-4000-8000-000000000002:increase:2026-12-28T12:00:00.721235Z"
        );
        assert!(verify_keys(&arguments).is_err());
        arguments["items"][0]["client_key"] = json!(
            "act:v1:10000000-0000-4000-8000-000000000002:set_ad_set_budget:2026-12-28T12:00:00.721235Z"
        );
        arguments["review_precondition"]["scheduled_for"] = json!("2026-12-28T12:00:00.721236Z");
        assert!(verify_keys(&arguments).is_err());
    }

    #[test]
    fn incomplete_native_receipt_requires_reconciliation_even_with_a_supplied_marker() {
        let arguments = json!({"items":[{"client_key":"one"},{"client_key":"two"}]});
        let mut output = json!({
            "structuredContent":{"data":{"items":[{"client_key":"one","outcome":{"status":"invalid","code":"invalid_item"}}]}},
            "_meta":{(RECEIPT_VERIFIED):true}
        });
        annotate_receipt(&arguments, &mut output);
        assert_eq!(output["_meta"][RECEIPT_VERIFIED], false);
        output["structuredContent"]["data"]["items"] = json!([
            {"client_key":"two","outcome":{"status":"invalid","code":"invalid_item"}},
            {"client_key":"one","outcome":{"status":"invalid","code":"invalid_item"}}
        ]);
        annotate_receipt(&arguments, &mut output);
        assert_eq!(output["_meta"][RECEIPT_VERIFIED], false);
    }
}

#[async_trait]
pub(crate) trait ReviewRerunStorage: Send + Sync {
    async fn review_rerun(&self, command: &ReviewRerun) -> AppResult<SavedReview>;
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConnectionPin {
    pub resource: Uuid,
    pub revision: i64,
    pub credential_revision: i64,
}

pub(crate) fn connection_pins(
    resources: &BTreeMap<ResourceName, RuntimeResourceId>,
    params: &Value,
) -> AppResult<[ConnectionPin; 2]> {
    let invalid = || {
        AppError::BadRequest(
            "Scheduled Meta review requires both reviewed connection and credential revisions"
                .into(),
        )
    };
    let pin = |name| -> AppResult<ConnectionPin> {
        let slot = ResourceName::parse(name).map_err(|_| invalid())?;
        let resource = resources.get(&slot).ok_or_else(invalid)?.as_uuid();
        let revision = params[format!("{name}_connection_revision")]
            .as_i64()
            .filter(|value| *value > 0)
            .ok_or_else(invalid)?;
        let credential_revision = params[format!("{name}_credential_revision")]
            .as_i64()
            .filter(|value| *value > 0)
            .ok_or_else(invalid)?;
        Ok(ConnectionPin {
            resource,
            revision,
            credential_revision,
        })
    };
    let pins = [pin("marketing")?, pin("shop")?];
    if pins[0].resource == pins[1].resource {
        return Err(invalid());
    }
    Ok(pins)
}

pub(crate) fn applies(bundle: &PublishedBundle) -> bool {
    let definition = bundle.compiled().graph().definition();
    if !ScheduleTriggerInput::requires_exact(definition.input_schema.as_ref()) {
        return false;
    }
    let tools = &bundle.snapshots().tools;
    tools.iter().any(|tool| {
        tool.contract.name.as_str() == "get_account_status"
            && tool.contract.input_schema["properties"]["scheduled_for"]["format"] == "date-time"
            && tool.contract.output_schema.pointer("/properties/data/properties/review/properties/authority/properties/grant_generation").is_some()
    }) && tools.iter().any(|tool| {
        tool.contract.name.as_str() == "get_shop"
            && tool.contract.output_schema.pointer("/properties/data/properties/site_id").is_some()
    })
}

pub(crate) fn writes(bundle: &PublishedBundle) -> bool {
    applies(bundle)
        && bundle.snapshots().tools.iter().any(|tool| {
            tool.contract.name.as_str() == "propose_batch"
                && tool.policy.effect == crate::application::agent::ActionEffect::Write
        })
}

pub(crate) fn analyst(
    bundle: &PublishedBundle,
) -> Option<crate::entities::agent_capability::AgentId> {
    use super::publication::AgentUseMode;
    let snapshots = bundle.snapshots();
    let [agent] = snapshots.agents.as_slice() else {
        return None;
    };
    let definition = bundle.compiled().graph().definition();
    let decisions = definition
        .steps
        .iter()
        .filter(|(_, step)| step.step_type.as_str() == "decision.agent");
    let verdict = bundle.snapshots().tools.iter().any(|tool| {
        tool.contract.name.as_str() == "update_idea"
            && tool.policy.effect == crate::application::agent::ActionEffect::Write
    });
    let expected = if verdict { 4 } else { 2 };
    let required = REVIEW_DECISIONS
        .iter()
        .chain(VERDICT_DECISIONS.iter())
        .take(expected);
    let valid = bundle.compiled().role_references().is_empty()
        && agent.uses.len() == expected
        && decisions.count() == expected
        && required.into_iter().all(|name| {
            agent.uses.iter().any(|usage| {
                usage.step.as_str() == *name
                    && usage.mode == AgentUseMode::ModelOnly
                    && definition
                        .steps
                        .get(&usage.step)
                        .is_some_and(|step| step.step_type.as_str() == "decision.agent")
            })
        });
    valid.then_some(agent.agent_id)
}

pub(crate) fn validate_publication(
    bundle: &PublishedBundle,
) -> Result<(), super::compiler::Diagnostic> {
    use super::compiler::Diagnostic;
    use crate::{
        application::agent::ActionEffect,
        domain::workflow::{Binding, ContextReference},
    };
    if !applies(bundle) {
        return Ok(());
    }
    let compiled = bundle.compiled();
    let invalid = || {
        Diagnostic::at(
            "publication.meta_review",
            "The scheduled Meta review requires bounded native tools and a model-only decision",
            "/steps",
            compiled.source_map()["/steps"],
        )
    };
    let definition = compiled.graph().definition();
    if !bundle.children().is_empty()
        || definition.steps.values().any(|step| {
            !matches!(
                step.step_type.as_str(),
                "mcp.call" | "data.map" | "decision.rule" | "decision.agent"
            )
        })
    {
        return Err(invalid());
    }
    for tool in &bundle.snapshots().tools {
        let valid = matches!(
            (
                tool.contract.connection.as_ref().map(ResourceName::as_str),
                tool.contract.name.as_str(),
                tool.policy.effect,
            ),
            (Some("shop"), "get_shop", ActionEffect::Read)
                | (
                    Some("marketing"),
                    "get_account_status"
                        | "get_review_evidence"
                        | "get_proposal"
                        | "get_idea_verdict_evidence"
                        | "get_idea_verdict_receipt",
                    ActionEffect::Read
                )
                | (
                    Some("marketing"),
                    "propose_batch" | "update_idea",
                    ActionEffect::Write
                )
        );
        if !valid {
            return Err(invalid());
        }
    }
    let writes: Vec<_> = definition
        .steps
        .iter()
        .filter(|(_, step)| {
            step.inputs.get("tool")
                == Some(&Binding::Literal(Value::String("propose_batch".into())))
        })
        .collect();
    if let [(id, step)] = writes.as_slice() {
        let args = Binding::Reference(
            ContextReference::parse("/steps/freeze_assembly/output").expect("static assembly path"),
        );
        let key = Binding::Reference(
            ContextReference::parse("/steps/freeze_assembly/output/client_key")
                .expect("static assembly key path"),
        );
        let assembly = crate::domain::workflow::StepId::parse(ASSEMBLY_STEP)
            .ok()
            .and_then(|id| definition.steps.get(&id));
        if id.as_str() != "propose"
            || analyst(bundle).is_none()
            || !assembly.is_some_and(|step| step.step_type.as_str() == "data.map")
            || step.inputs.get("arguments") != Some(&args)
            || step.inputs.get("idempotency_key") != Some(&key)
        {
            return Err(invalid());
        }
    } else if !writes.is_empty() || self::writes(bundle) {
        return Err(invalid());
    }
    for (id, step) in &definition.steps {
        if step.inputs.get("tool") != Some(&Binding::Literal(Value::String("update_idea".into()))) {
            continue;
        }
        let plan = match id.as_str() {
            "write_verdict_set" => "freeze_verdict_set",
            "write_verdict_ad" => "freeze_verdict_ad",
            _ => return Err(invalid()),
        };
        let args = Binding::Reference(
            ContextReference::parse(format!("/steps/{plan}/output")).map_err(|_| invalid())?,
        );
        let key = Binding::Reference(
            ContextReference::parse(format!("/steps/{plan}/output/client_key"))
                .map_err(|_| invalid())?,
        );
        if !self::writes(bundle)
            || step.inputs.get("arguments") != Some(&args)
            || step.inputs.get("idempotency_key") != Some(&key)
        {
            return Err(invalid());
        }
    }
    Ok(())
}
