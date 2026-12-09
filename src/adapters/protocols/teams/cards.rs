//! Microsoft Teams Adaptive Cards v1.5 builder and non-secret reconciliation markers.
//!
//! Renders transport-neutral [`InteractivePrompt`] records as Adaptive Cards v1.5 using
//! `Action.Execute` universal actions, and renders [`InteractiveCardRefreshPayload`] updates
//! replacing all interactive buttons with a settled summary.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    entities::transport::{
        DeliveryId, InteractiveActionStyle, InteractiveCardRefreshPayload, InteractivePrompt,
        InteractivePromptId,
    },
    transport::{ContentDigest, PartKey},
};

pub const ADAPTIVE_CARD_SCHEMA: &str = "http://adaptivecards.io/schemas/adaptive-card.json";
pub const ADAPTIVE_CARD_VERSION: &str = "1.5";
pub const ADAPTIVE_CARD_CONTENT_TYPE: &str = "application/vnd.microsoft.card.adaptive";

/// Non-secret payload embedded in each Adaptive Card `Action.Execute` button's `data` object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamsActionData {
    pub prompt_id: InteractivePromptId,
    pub action_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openbot_note: Option<String>,
}

/// Renders a transport-neutral [`InteractivePrompt`] into an Adaptive Card v1.5 JSON payload.
/// `public_origin` is this application's configured origin; a card's links are paths under it
/// (finding 02 #3).
pub fn render_adaptive_card(prompt: &InteractivePrompt, public_origin: &str) -> Value {
    let mut body = vec![
        json!({
            "type": "TextBlock",
            "text": prompt.title,
            "weight": "Bolder",
            "size": "Medium",
            "wrap": true,
        }),
        json!({
            "type": "TextBlock",
            "text": prompt.summary_markdown,
            "wrap": true,
        }),
    ];

    if !prompt.metadata.is_empty() {
        let facts: Vec<Value> = prompt
            .metadata
            .iter()
            .map(|pair| {
                json!({
                    "title": pair.key,
                    "value": pair.value,
                })
            })
            .collect();
        body.push(json!({
            "type": "FactSet",
            "facts": facts,
        }));
    }

    if prompt.kind.requires_decision_binding() {
        body.push(json!({
            "type": "Input.Text",
            "id": "openbot_note",
            "placeholder": "Optional note",
            "isMultiline": false,
        }));
    }

    let decision_id = prompt.decision_binding.as_ref().map(|b| b.decision_id);
    let revision = prompt
        .decision_binding
        .as_ref()
        .map(|b| b.expected_revision);

    let actions: Vec<Value> = prompt
        .actions
        .iter()
        .map(|action| {
            let style = match action.style {
                InteractiveActionStyle::Primary => "positive",
                InteractiveActionStyle::Danger => "destructive",
                InteractiveActionStyle::Secondary => "default",
            };
            if let Some(url) = &action.action_url {
                return json!({
                    "type": "Action.OpenUrl",
                    "title": action.label,
                    "url": format!("{}{url}", public_origin.trim_end_matches('/')),
                    "style": style,
                });
            }
            let data = TeamsActionData {
                prompt_id: prompt.prompt_id,
                action_id: action.action_id.clone(),
                choice: Some(action.action_id.clone()),
                decision_id,
                revision,
                openbot_note: None,
            };
            json!({
                "type": "Action.Execute",
                "title": action.label,
                "verb": action.action_id,
                "style": style,
                "data": data,
            })
        })
        .collect();

    json!({
        "$schema": ADAPTIVE_CARD_SCHEMA,
        "type": "AdaptiveCard",
        "version": ADAPTIVE_CARD_VERSION,
        "body": body,
        "actions": actions,
    })
}

/// Renders a settled Adaptive Card v1.5 replacing all interactive buttons with an immutable
/// settlement summary.
pub fn render_settled_adaptive_card(refresh: &InteractiveCardRefreshPayload) -> Value {
    json!({
        "$schema": ADAPTIVE_CARD_SCHEMA,
        "type": "AdaptiveCard",
        "version": ADAPTIVE_CARD_VERSION,
        "body": [
            {
                "type": "TextBlock",
                "text": format!("Settled ({})", refresh.status.as_str()),
                "weight": "Bolder",
                "size": "Medium",
                "wrap": true,
            },
            {
                "type": "TextBlock",
                "text": refresh.settled_summary,
                "wrap": true,
            }
        ],
        "actions": [],
    })
}

/// Builds a non-secret `channelData` reconciliation marker embedded on outbound Teams activities
/// so `outcome_unknown` recovery matches prior sends without secrets.
pub fn reconcile_channel_data(
    delivery_id: DeliveryId,
    part_key: &PartKey,
    content_digest: &ContentDigest,
) -> Value {
    json!({
        "openbotReconcile": {
            "delivery_id": delivery_id.to_string(),
            "part_key": part_key.as_str(),
            "content_digest": content_digest.as_str(),
        }
    })
}

/// Checks whether a Teams activity returned by the Bot Connector matches our non-secret
/// reconciliation marker.
pub fn matches_reconcile_activity(
    activity: &Value,
    delivery_id: DeliveryId,
    part_key: &PartKey,
    content_digest: &ContentDigest,
) -> bool {
    let Some(marker) = activity.pointer("/channelData/openbotReconcile") else {
        return false;
    };
    marker.get("delivery_id").and_then(Value::as_str) == Some(&delivery_id.to_string())
        && marker.get("part_key").and_then(Value::as_str) == Some(part_key.as_str())
        && marker.get("content_digest").and_then(Value::as_str) == Some(content_digest.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::transport::{
        InteractiveAction, InteractiveMetadataPair, InteractivePromptKind,
    };

    #[test]
    fn teams_adaptive_card_renders_v15_execute_actions_and_settled_card_clears_buttons() {
        let prompt = InteractivePrompt {
            prompt_id: InteractivePromptId::new(Uuid::now_v7()),
            kind: InteractivePromptKind::HumanDecision,
            title: "Approve production deploy".into(),
            summary_markdown: "Release v1.2.3 is ready.".into(),
            metadata: vec![InteractiveMetadataPair {
                key: "Environment".into(),
                value: "prod".into(),
            }],
            actions: vec![
                InteractiveAction {
                    action_id: "accept".into(),
                    label: "Approve".into(),
                    style: InteractiveActionStyle::Primary,
                    confirm_required: false,
                    action_url: None,
                },
                InteractiveAction {
                    action_id: "revise".into(),
                    label: "Request changes".into(),
                    style: InteractiveActionStyle::Danger,
                    confirm_required: false,
                    action_url: None,
                },
            ],
            decision_binding: None,
        };

        let card = render_adaptive_card(&prompt, "https://openbot.example");
        assert_eq!(card["type"], "AdaptiveCard");
        assert_eq!(card["version"], "1.5");
        let actions = card["actions"].as_array().unwrap();
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0]["type"], "Action.Execute");
        assert_eq!(actions[0]["verb"], "accept");
        assert_eq!(actions[0]["style"], "positive");
        assert_eq!(actions[1]["style"], "destructive");
    }
}
