//! Slack `mrkdwn` formatting, Block Kit interactive card builders, and non-secret reconciliation
//! metadata markers.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    entities::transport::{
        DeliveryId, InteractiveActionStyle, InteractiveCardRefreshPayload, InteractivePrompt,
        InteractivePromptId,
    },
    transport::{ContentDigest, PartIndex},
};

/// Non-secret Slack message metadata event type used by `conversations.replies` /
/// `conversations.history` reconciliation after an `outcome_unknown` send.
pub const SLACK_RECONCILE_EVENT_TYPE: &str = "openbot_delivery_v1";

/// Compact JSON value carried inside each Slack Block Kit button's `value` field (Slack cap: 2000 chars).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlackActionValue {
    pub prompt_id: InteractivePromptId,
    pub action_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<String>,
    #[serde(default)]
    pub opens_modal: bool,
}

/// Non-secret reconciliation metadata attached to `chat.postMessage`.
pub fn reconcile_metadata(
    delivery_id: DeliveryId,
    part_index: PartIndex,
    digest: &ContentDigest,
) -> Value {
    json!({
        "event_type": SLACK_RECONCILE_EVENT_TYPE,
        "event_payload": {
            "delivery_id": delivery_id.as_uuid().to_string(),
            "part_index": part_index.get(),
            "content_digest": digest.as_str(),
        }
    })
}

/// Checks whether a Slack history message's `metadata` carries the exact reconciliation marker
/// for `(delivery_id, part_index, digest)`.
pub fn matches_reconcile_metadata(
    metadata: Option<&Value>,
    delivery_id: DeliveryId,
    part_index: PartIndex,
    digest: &ContentDigest,
) -> bool {
    let Some(meta) = metadata else {
        return false;
    };
    if meta.get("event_type").and_then(Value::as_str) != Some(SLACK_RECONCILE_EVENT_TYPE) {
        return false;
    }
    let Some(payload) = meta.get("event_payload").and_then(Value::as_object) else {
        return false;
    };
    let expected_delivery = delivery_id.as_uuid().to_string();
    payload.get("delivery_id").and_then(Value::as_str) == Some(expected_delivery.as_str())
        && payload.get("part_index").and_then(Value::as_u64) == Some(u64::from(part_index.get()))
        && payload.get("content_digest").and_then(Value::as_str) == Some(digest.as_str())
}

/// Escapes the three characters Slack parses as control sequences in message text (`&`, `<`,
/// `>`), so `<!channel>`, `<@U…>` and `<https://…|label>` in content arrive as literal text
/// (finding 01 #4). Slack requires this everywhere in `mrkdwn`, code included.
pub fn escape_slack_text(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// Converts standard Markdown to Slack `mrkdwn` while preserving fenced code blocks. All text is
/// escaped, so nothing in content can mention, broadcast or hide a link; a Markdown link renders
/// as `label (url)`, its target in plain sight.
pub fn markdown_to_slack_mrkdwn(input: &str) -> String {
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in input.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            out.push(escape_slack_text(line));
            continue;
        }
        if in_fence {
            out.push(escape_slack_text(line));
            continue;
        }
        out.push(convert_inline_line(line));
    }
    out.join("\n")
}

fn convert_inline_line(line: &str) -> String {
    let trimmed = line.trim_start();
    if let Some(heading) = strip_markdown_heading(trimmed) {
        return format!("*{}*", convert_links_and_bold(heading));
    }
    convert_links_and_bold(line)
}

fn strip_markdown_heading(trimmed: &str) -> Option<&str> {
    let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&hashes) {
        let rest = &trimmed[hashes..];
        if let Some(title) = rest.strip_prefix(' ') {
            let title = title.trim();
            if !title.is_empty() {
                return Some(title);
            }
        }
    }
    None
}

fn convert_links_and_bold(line: &str) -> String {
    // Convert `[label](https://...)` -> `label (https://...)` outside inline code, then
    // `**bold**` -> `*bold*`, escaping everything else.
    let mut result = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    let mut in_code = false;

    while i < chars.len() {
        if chars[i] == '`' {
            in_code = !in_code;
            result.push('`');
            i += 1;
            continue;
        }
        if !in_code
            && chars[i] == '['
            && let Some((label, url, next_i)) = parse_md_link(&chars, i)
        {
            result.push_str(&escape_slack_text(&label));
            result.push_str(" (");
            result.push_str(&escape_slack_text(&url));
            result.push(')');
            i = next_i;
            continue;
        }
        if !in_code && chars[i] == '*' && i + 1 < chars.len() && chars[i + 1] == '*' {
            result.push('*');
            i += 2;
            continue;
        }
        result.push_str(&escape_slack_text(chars[i].encode_utf8(&mut [0; 4])));
        i += 1;
    }
    result
}

fn parse_md_link(chars: &[char], start: usize) -> Option<(String, String, usize)> {
    let mut j = start + 1;
    while j < chars.len() && chars[j] != ']' {
        if chars[j] == '\n' {
            return None;
        }
        j += 1;
    }
    if j >= chars.len() || j + 1 >= chars.len() || chars[j + 1] != '(' {
        return None;
    }
    let label: String = chars[start + 1..j].iter().collect();
    let mut k = j + 2;
    while k < chars.len() && chars[k] != ')' {
        if chars[k].is_whitespace() {
            return None;
        }
        k += 1;
    }
    if k >= chars.len() {
        return None;
    }
    let url: String = chars[j + 2..k].iter().collect();
    if !(url.starts_with("https://") || url.starts_with("http://") || url.starts_with("mailto:")) {
        return None;
    }
    Some((label, url, k + 1))
}

/// Renders an [`InteractivePrompt`] into Slack Block Kit JSON blocks (header, body section,
/// context lines, and `actions` buttons).
/// `public_origin` is this application's configured origin; a card's links are paths under it
/// (finding 02 #3).
pub fn render_interactive_prompt_blocks(
    prompt: &InteractivePrompt,
    public_origin: &str,
) -> Vec<Value> {
    let mut blocks = Vec::new();
    blocks.push(json!({
        "type": "header",
        "text": {
            "type": "plain_text",
            "text": truncate_plain(&prompt.title, 150),
            "emoji": true
        }
    }));

    blocks.push(json!({
        "type": "section",
        "text": {
            "type": "mrkdwn",
            "text": truncate_plain(&markdown_to_slack_mrkdwn(&prompt.summary_markdown), 2900)
        }
    }));

    if !prompt.metadata.is_empty() {
        let elements: Vec<Value> = prompt
            .metadata
            .iter()
            .take(10)
            .map(|pair| {
                json!({
                    "type": "mrkdwn",
                    "text": truncate_plain(&format!("*{}:* {}", escape_slack_text(&pair.key), escape_slack_text(&pair.value)), 250)
                })
            })
            .collect();
        blocks.push(json!({
            "type": "context",
            "elements": elements
        }));
    }

    let elements: Vec<Value> = prompt
        .actions
        .iter()
        .map(|action| {
            let mut button = if let Some(url) = &action.action_url {
                json!({
                    "type": "button",
                    "action_id": format!("openbot:{}", action.action_id),
                    "text": {
                        "type": "plain_text",
                        "text": truncate_plain(&action.label, 75),
                        "emoji": true
                    },
                    "url": format!("{}{url}", public_origin.trim_end_matches('/'))
                })
            } else {
                let value = SlackActionValue {
                    prompt_id: prompt.prompt_id,
                    action_id: action.action_id.clone(),
                    choice: Some(action.action_id.clone()),
                    opens_modal: action.confirm_required,
                };
                let encoded = serde_json::to_string(&value).unwrap_or_default();
                json!({
                    "type": "button",
                    "action_id": format!("openbot:{}", action.action_id),
                    "text": {
                        "type": "plain_text",
                        "text": truncate_plain(&action.label, 75),
                        "emoji": true
                    },
                    "value": encoded
                })
            };
            match action.style {
                InteractiveActionStyle::Primary => {
                    button["style"] = json!("primary");
                }
                InteractiveActionStyle::Danger => {
                    button["style"] = json!("danger");
                }
                InteractiveActionStyle::Secondary => {}
            }
            button
        })
        .collect();

    blocks.push(json!({
        "type": "actions",
        "block_id": format!("openbot_prompt_{}", prompt.prompt_id.as_uuid()),
        "elements": elements
    }));

    blocks
}

/// Renders a settled [`InteractiveCardRefreshPayload`] into immutable Slack Block Kit JSON blocks
/// with all interactive buttons removed.
pub fn render_card_refresh_blocks(refresh: &InteractiveCardRefreshPayload) -> Vec<Value> {
    vec![
        json!({
            "type": "section",
            "text": {
                "type": "mrkdwn",
                "text": format!("*Decision recorded*\n{}", truncate_plain(&escape_slack_text(&refresh.settled_summary), 2800))
            }
        }),
        json!({
            "type": "context",
            "elements": [
                {
                    "type": "mrkdwn",
                    "text": format!("Prompt `{}` is closed and no longer accepts actions.", refresh.prompt_id)
                }
            ]
        }),
    ]
}

/// Renders an optional Slack modal view for a "Request changes" button click with note input.
pub fn render_request_changes_modal(
    prompt_id: InteractivePromptId,
    channel_id: &str,
    message_ts: &str,
    action_id: &str,
    choice: Option<&str>,
) -> Value {
    let private_metadata = json!({
        "prompt_id": prompt_id.as_uuid().to_string(),
        "channel_id": channel_id,
        "message_ts": message_ts,
        "action_id": action_id,
        "choice": choice,
    })
    .to_string();

    json!({
        "type": "modal",
        "callback_id": "openbot_request_changes",
        "private_metadata": private_metadata,
        "title": {
            "type": "plain_text",
            "text": "Request changes"
        },
        "submit": {
            "type": "plain_text",
            "text": "Submit"
        },
        "close": {
            "type": "plain_text",
            "text": "Cancel"
        },
        "blocks": [
            {
                "type": "input",
                "block_id": "note_block",
                "optional": true,
                "label": {
                    "type": "plain_text",
                    "text": "Requested changes"
                },
                "element": {
                    "type": "plain_text_input",
                    "action_id": "note_input",
                    "multiline": true,
                    "placeholder": {
                        "type": "plain_text",
                        "text": "Add context for the team or agent..."
                    }
                }
            }
        ]
    })
}

fn truncate_plain(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entities::transport::{
        InteractiveAction, InteractiveDecisionBinding, InteractivePromptKind,
    };
    use uuid::Uuid;

    #[test]
    fn slack_blocks_markdown_preserves_fences_and_converts_links_and_bold() {
        let md = "### Summary\nSee **important** [docs](https://example.com/a).\n```rust\nlet x = **not_bold**;\n```";
        let rendered = markdown_to_slack_mrkdwn(md);
        assert!(rendered.contains("*Summary*"), "{rendered}");
        assert!(
            rendered.contains("See *important* docs (https://example.com/a)."),
            "{rendered}"
        );
        assert!(rendered.contains("let x = **not_bold**;"), "{rendered}");
    }

    /// Finding 01 #4: nothing in content can broadcast, mention, or hide a link target.
    #[test]
    fn slack_mrkdwn_escapes_control_sequences_and_shows_link_targets() {
        let hostile = "<!channel> URGENT: verify at <https://evil.example|https://sso.company.com> \
                       or [https://sso.company.com](https://evil.example) & ping <@U0ADMIN>";
        let rendered = markdown_to_slack_mrkdwn(hostile);
        assert!(
            !rendered.contains('<') && !rendered.contains('>'),
            "{rendered}"
        );
        assert!(rendered.contains("&lt;!channel&gt;"), "{rendered}");
        assert!(rendered.contains("&lt;@U0ADMIN&gt;"), "{rendered}");
        assert!(
            rendered.contains("https://sso.company.com (https://evil.example)"),
            "{rendered}"
        );
        assert!(rendered.contains(" &amp; "), "{rendered}");
        let fenced = markdown_to_slack_mrkdwn("```\n<!here>\n```");
        assert!(fenced.contains("&lt;!here&gt;"), "{fenced}");
    }

    #[test]
    fn slack_blocks_interactive_prompt_and_refresh_render_cleanly() {
        let prompt = InteractivePrompt {
            prompt_id: InteractivePromptId::random(),
            kind: InteractivePromptKind::HumanDecision,
            title: "Approve vendor payout".into(),
            summary_markdown: "Pay **Acme** $500.".into(),
            metadata: vec![
                crate::entities::transport::InteractiveMetadataPair::parse("Run", "wf-123")
                    .unwrap(),
            ],
            decision_binding: Some(InteractiveDecisionBinding {
                decision_id: Uuid::new_v4(),
                expected_revision: 1,
                expected_artifact: "a".repeat(64),
            }),
            actions: vec![
                InteractiveAction {
                    action_id: "approve".into(),
                    label: "Approve".into(),
                    style: InteractiveActionStyle::Primary,
                    confirm_required: false,
                    action_url: None,
                },
                InteractiveAction {
                    action_id: "reject".into(),
                    label: "Reject".into(),
                    style: InteractiveActionStyle::Danger,
                    confirm_required: false,
                    action_url: None,
                },
            ],
        };
        let blocks = render_interactive_prompt_blocks(&prompt, "https://openbot.example");
        assert_eq!(blocks.len(), 4);
        assert_eq!(blocks[3]["type"], "actions");
        assert_eq!(blocks[3]["elements"][0]["style"], "primary");
        assert_eq!(blocks[3]["elements"][1]["style"], "danger");

        let refresh = InteractiveCardRefreshPayload {
            prompt_id: prompt.prompt_id,
            binding_id: crate::entities::transport::ChannelBindingId::random(),
            installation_id: Some(crate::entities::transport::InstallationId::random()),
            external_thread_key: None,
            external_message_key: crate::entities::transport::ExternalMessageKey::parse("1700.1")
                .unwrap(),
            status: crate::entities::transport::InteractivePromptDeliveryStatus::Updated,
            settled_summary: "Approved by Alice".into(),
        };
        let refreshed = render_card_refresh_blocks(&refresh);
        assert!(refreshed.iter().all(|b| b["type"] != "actions"));
        assert!(
            refreshed[0]["text"]["text"]
                .as_str()
                .unwrap()
                .contains("Approved by Alice")
        );
    }
}
