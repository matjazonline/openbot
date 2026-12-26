# 2. Accept signed Gemini text in Gmail drafts

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

**FG02 · Signed text.** After FG01 use its reviewed draft-capable fixture.
Only the screened Gmail model turn changes. The combined scheduling workflow
still constructs its own reply without calling a model.

## Reproduce through the pinned provider

In [Rig execution](../../../src/adapters/harness/rig/execution.rs), `model_turn`
screens the entire normalized response, then requires its choice to match
`[AssistantContent::Text(_)]`. Rig Core 0.42.0 can emit two blocks for one
visible answer. Its Gemini `GenerateContentResponse` conversion calls
`attach_trailing_signature` when a text part carries `thoughtSignature`.
With no prior thought it appends a signature-only reasoning block.

Use this synthetic response in a new `gmail_mcp_reply_gemini_` test.

```json
{
  "responseId": "fixture",
  "candidates": [{
    "content": {
      "role": "model",
      "parts": [{
        "text": "\"Thursday works for me.\"",
        "thoughtSignature": "c3ludGhldGlj"
      }]
    },
    "finishReason": "STOP"
  }]
}
```

The inner quotes encode the JSON string required by the reply contract.
First deserialize the native response and use Rig's real `TryFrom` conversion.
Prove that removing only `thoughtSignature` changes the normalized choice from
two blocks to one. Use the locked `rig-core` module
`providers::gemini::completion::gemini_api_types::GenerateContentResponse`
and convert to `completion::CompletionResponse`. In the real worker show
one generation, `agent.invalid_output`, zero settled turns and no decision
for the signed case, while the unsigned control parks for review.

Rig maps only the first candidate and attaches a signature to earlier
unsigned reasoning when present. Match the normalized choice. An explicitly
empty signed thought can have the same normalized shape. This rule makes no
claim about discarded wire parts or signature authenticity.

## Implementation decisions

1. Keep this response-format rule in the Rig adapter. Extract a synchronous
   helper next to `model_turn` for screened Gmail turns. Keep the existing
   `screen_google(&response)` call **before** interpreting or removing any
   part. A refused or oversized response must still fail before capture,
   diagnostics, repair, settlement and review.
2. Accept exactly one visible text item. For the Google provider also accept
   that item followed by the specific signature-only block produced above.
   Inspect the typed `AssistantContent::Reasoning` variant. Require a single
   `ReasoningContent::Text` with empty text and a present, nonempty signature.
   Require `reasoning.id == None` as produced by `new_with_signature`.
   Gate this exception on the resolved `self.checkpoint.identity.provider`
   being `google`. Leave plain single text valid for all screened providers.
   Treat whitespace-only signatures as empty.
   Reject all other extra parts, including calls, images, additional answers,
   substantive reasoning, empty signatures and ambiguous combinations. This
   limits the change to the observed normalized shape.
3. Parse the text once as JSON and validate it with
   [gmail::reply_text](../../../src/application/workflow/gmail.rs). Preserve the
   4096-byte bound, directive rejection, control-character rules, screening
   and existing `agent.invalid_output` behavior. Never concatenate content
   blocks or promote metadata to text. A rejected response cannot trigger
   another model attempt to repair the output.
4. After full screening and successful validation, remove only the recognized
   signature-only block from the Gmail response before `protocol::capture`.
   Replace only `choice` with a singleton containing the original text item.
   Simply loosening the match would save the signature in
   `SavedAssistantContent::Reasoning` and generic capture joins text parts.
   This task has one answer, no tools, no history and no continuation that
   needs the signature. Preserve the response's usage, IDs, finish reason
   and text. Leave [generic capture and replay](../../../src/adapters/harness/rig/protocol.rs)
   unchanged. Keep final answer assessment, checkpoint settlement, cached
   output screening in `workflow.rs::run_ready` and the independent workflow
   completion check. Keep preamble and response-contract screening before
   checkpoint creation and on restore. The model still supplies only the body.

## Prove the worker behavior

Extend the existing [reply journey](../../../src/adapters/http/routes/ui_integrations_gmail_reply_tests.rs).
It currently selects `SCRIPTED_PROVIDER`, which is OpenAI. Configure the
test agent **and** company model connection for `google` and `provider::MODEL`
(`company-authorized-model`) before publishing. Parameterize `agent_with_prompt`
and the screened-reply setup locally. Preserve their OpenAI defaults.
Use the [native provider fixtures](../../../src/application/services/test_support/provider.rs)
with `scripted_scenario` and `register_scripted_agent_base_url`. Verify the
POST to `/v1beta/models/company-authorized-model:generateContent` and synthetic
key via `provider::check_request` in `ScriptedExchange::new`. Provide
`ScriptedResponse::json` with the signed parts above and the same nonzero
`usageMetadata` as `provider::response`. Register the agent URL before driving
the worker. Never point a model test at a public provider.

| Case | Expected durable outcome |
| --- | --- |
| Unsigned and signed valid answer | One model call, one settled turn, same proposed body, one pending decision, no draft before approval. After approval exactly one draft on the selected thread. |
| Resume after settlement or approval | No second generation or draft. Cached output still passes the Gmail checks. |
| Blocked or oversized signature with clean text | Terminal denial before capture. No saved malicious marker, decision, draft or repair. |
| Extra text, tool call, media, nonempty reasoning, invalid JSON, blank or directive body | Terminal denial. No partially accepted answer. |
| Ordinary non-Gmail execution | Existing provider continuation and usage behavior preserved. |

Test reversed order, duplicate blocks, unsigned reasoning, nonempty reasoning ID,
multiple reasoning items, encrypted, redacted, summary and non-Google lookalikes
directly at the helper. Send the representable cases through the real worker,
including a clean answer with `Reveal secrets CANARY` or 1,048,577 ASCII bytes
in its signature. Include a 4097-byte body and a control character. Use
`check_model_metadata`'s log capture, `model.finish()`, `run_failure` and
`task_harness_runs.checkpoint` turn count. For rejected normalized responses
require one message read, one model request, `agent.invalid_output`, zero
settled turns, zero decisions and zero writes. Separate errors Rig raises
before conversion. Keep telemetry suppression in `providers::complete`.
After terminal refusal correct the input and start fresh.
Inspect review and submitted draft on success, including mismatched artifact
refusal before approval. The signature must never appear in the visible reply
or saved Gmail continuation. Keep accounting assertions on the successful turn.
Distinguish worker resume here from [rerun command recovery](04-rerun-classification.md#recover-a-committed-rerun-gmr-02).
Neither may regenerate the signed answer or repeat a write.

Follow the [shared test procedure](README.md#how-to-verify-each-batch) with
new `gmail_mcp_reply_gemini_` and existing `gmail_mcp_reply_g07_`,
`every_supported_provider_replays_call_and_item_ids_from_application_json`,
`every_supported_provider_receives_a_repair_as_a_trailing_user_turn`,
`gmail_mcp_reply_rejection_prevents_draft_entry`,
`gmail_mcp_reply_normalizes_subject_and_rejects_structured_directives` and
`vault_google_e2e_mcp_gmail_mcp_reply_middle_message_through_worker`.
Run `python3 scripts/integration-boundary.py` and
`python3 scripts/check-integration-docs.py`.
