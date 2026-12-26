# 1. Align Gmail search with the Google MCP contract

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

**FG01 · Search and continuation.** Start on the [reviewed baseline](README.md).
The form and API must agree with the worker, the reviewed operation and the
sealed sample on both `gmail_mcp-read_only` and `gmail_mcp-reply_draft`.

## Failure to reproduce

At `735deef7` the initial form and continuation build `includeSpamTrash` and
`messageFormat`. The [Google search_threads reference](https://developers.google.com/workspace/gmail/api/reference/mcp/tools_list/search_threads)
lists `includeTrash` and `view`. The local allowlist rejects the documented
keys and the workflow requires the other pair. Even a hand-authored workflow
using the documented request cannot pass those checks.

In [ui_integrations_gmail_reply_tests.rs](../../../src/adapters/http/routes/ui_integrations_gmail_reply_tests.rs),
`tools()` constructs the server catalogue from the sample's `reviewed_tools`.
[GmailMailbox::call](../../../src/adapters/mcp/preparation_test_server.rs)
checks only the cursor for search. The existing empty-page case constructs
both commands in the test. Even a passing browser journey against that server
cannot establish the wire contract. Add `gmail_mcp_search_contract_` tests
before changing the sample.

1. Supply a test-owned `search_threads` input schema to the loopback server
   independent of sample JSON, production builders and constants. Use Google's
   field names and documented types. Reject unknown keys in this fixture and
   state that this is a deliberate test constraint. Keep a separate assertion
   on the exact received `tools/call` parameters. Record the reference URL and
   review date. A reference-derived fixture is synthetic evidence.
2. Run real discovery, review, publication, activation, start and worker execution
   against that catalogue. Exercise the form POST and an API start. Capture
   which boundary rejects the current request. Separately run the unchanged
   catalogue journey with an independent assertion on `server.gmail_calls()`
   to expose the old keys on the wire even if publication fails first against
   the new schema. Test the documented shape directly at the policy too.

Reuse `Journey::for_app`, discovery, review, confirmation and `Api::publish`.
For the read-only app offer and review only allowed reads. The existing
`connect_with_approval` reviews all offered tools, including a draft removed
by discovery for this app. Follow the scoped grant setup in
[four_grants](../../../src/adapters/http/routes/ui_integrations_calendar_connection_tests.rs).
Keep the provider-shaped schema separate from the stricter local constants.
Compare the fixture and sample reviewed schema structurally, and independently
check required fields and values on actual calls. Do not synthesize discovery
from the local allowlist. Confirm the linked reference before implementation.
Authenticated discovery and support for this view remain open live checks.

## One owner for search arguments

Use this exact OpenBot subset on both Gmail apps. The first page omits
`pageToken`. A subsequent page adds just that field.

```json
{
  "query": "subject:Thursday",
  "pageSize": 10,
  "includeTrash": false,
  "view": "THREAD_VIEW_MINIMAL"
}
```

| Input | Rule |
| --- | --- |
| `query` | Nonblank, at most 256 Unicode scalar values. Preserve the accepted string exactly through continuation. |
| `pageSize` | JSON integer 10. |
| `includeTrash` | Explicit boolean false. |
| `view` | Exact string `THREAD_VIEW_MINIMAL`. Preserve minimal message metadata. |
| `pageToken` | Optional opaque, nonblank string up to 4096 bytes. Reject explicit JSON null inside the wire arguments. |

1. In [manifests/google_mcp.rs](../../../src/application/integrations/manifests/google_mcp.rs)
   introduce a small typed search request with private fields and one checked
   constructor taking the query and optional cursor. Derive or build its canonical
   wire JSON there. For incoming JSON, extract query and optional token strictly,
   reconstruct the expected object and compare the entire object. This rejects
   extra, missing and mistyped fields without a second list of constants.
   Route `GoogleMcpTool::SearchThreads.validate_arguments` through it. Keep
   `get_thread` on `messageFormat: "MINIMAL"` and `get_message` on `"PLAIN_TEXT"`.
   Increment `GOOGLE_MCP_ARGUMENT_POLICY_VERSION` from 1 to 2. Verify its
   inclusion in [registry::policy](../../../src/application/integrations/registry.rs)
   for both products. Recreate Google reviews and consent on fresh test data.
   Use the existing crate-visible re-export in `manifests/mod.rs`.
2. Reuse that constructor from the initial and next-page branches in
   [runs/gmail.rs](../../../src/adapters/http/routes/workflows/ui/runs/gmail.rs).
   Keep the outer workflow input `query`, `page_token` and `arguments`.
   Only the inner object goes to Google. An absent or null outer cursor means
   first page. Generate continuation from the committed query and returned token.
   Remove `maxlength="256"` on the Gmail query alone. HTML measures UTF-16
   code units, so it can truncate even 129 supplementary scalars. Keep
   `required`, show the 256-character limit and use the shared Rust scalar
   check in `submit` before admission. Return a safe 400 for invalid search
   input and let the user correct it. Never shorten the query.
3. In [workflow/gmail.rs](../../../src/application/workflow/gmail.rs) let
   `check_inputs` call the shared validator and keep the comparisons with
   `context.input`. Remove the old fixed-field assertions. Preserve the
   independent receipt checks in `google_selection::verify_on` and the worker's
   `gmail_runtime::prove_on`. Confirm a changed query or cursor fails before
   provider entry. Keep screening and the exact reviewed input/output schema
   checks in preparation and dispatch. A query-only source may still build
   its argument object with literals, as the renewal fixture does.
4. Update [the sealed sample](../../../samples/gmail-mcp-read.json) in all three
   places — source input schema including required keys, sample input and
   reviewed tool schema. Update `definition` and `catalog` in
   [mcp_renewal_support.rs](../../../src/adapters/persistence/workflow/mcp_renewal_support.rs),
   route fixtures, and search-specific directive examples. Preserve the intent
   of negative tests. Check `git grep -n includeSpamTrash -- src samples scripts`
   and explain any remaining rejection fixtures. Avoid global replacements of
   `messageFormat`.

## Browser scalar boundary (GMR-05)

Extend [the authenticated journey](../../../scripts/tests/gmail-batch3-browser.mjs)
and its [Rust producer](../../../src/adapters/http/routes/ui_integrations_gmail_repair_tests.rs)
before changing the field. For each theme use real user input on **Gmail query**
(e.g. Playwright `keyboard.insertText` on the focused field). Assert the DOM
value equals `"😀".repeat(256)` before submission. The current limit can cut
the value in half. Follow the actual next-page link and POST both accepted
forms. Independently construct the expected string in Rust and require exact
equality on both recorded `gmail_calls()` search queries, no token then
`continue-page`. Do not derive expected values from the page or command.

Reopen a fresh form, insert 257 copies and check all 257 remain visible.
Observe the real POST and 400 with no run redirect, no admitted run or extra
MCP call. Use a response assertion here since the current `start` helper
waits for success. Return to the original ASCII journey on a fresh form.
Check the complete search call sequence and successful run count per theme
to catch an unintended extra submission. Keep the one draft and model call.
Run the [browser gate](03-mailbox-selection.md#browser-gate) before and after.

## Acceptance and focused checks

- GET `/ui/workflow-runs/gmail-selection?company_id=…&binding_id=…`, POST
  the rendered `command`, `query=subject:Thursday` and `accept=on` via
  `Api::ui_form`. Follow the redirect and `drive_fixture` to success. From the
  empty search step follow **Next search page**, submit its actual hidden
  command and acceptance, then drive the second run. Select thread T from
  that result. Compare both received `tools/call` names and entire argument
  objects to literals above, adding only `"pageToken":"continue-page"` on
  call two. Require one `get_thread`, three business calls total, zero drafts.
  Repeat through `Api::command` and `Api::start` on `POST /api/companies/{company}/workflow-bindings/{binding}/runs`
  using `search`, then `page` with the actual prior run and execution.
- Test exact query preservation including Unicode and spaces, 256/257 scalars,
  4096/4097 cursor bytes and an opaque cursor containing `+/=&`. Allow the
  test mailbox to issue and require that cursor in this case. Reject
  null inner cursor, changed outer query or token, and a mismatched inner
  object. Expect admission conflict for an edited predecessor and no extra
  calls even if a bad inner object fails only during execution. Force live
  input and output schema drift separately after review. Expect no business
  entry until a fresh review. A provider error or malformed page yields no usable continuation.
- Confirm the sealed example compiles and executes without network access.
  Assert the actual serialized arguments match the independent fixture. Exercise
  both old keys, alternate views, omitted fixed fields, wrong scalar types,
  extra keys, out-of-bounds inputs, and a blocked query. Invalid cases produce
  zero business calls for that submission. Keep the existing empty-page continuation control.
- Follow the [shared test procedure](README.md#how-to-verify-each-batch) with
  new `gmail_mcp_search_contract_` and existing `gmail_mcp_selection_page_after_empty_first_result`,
  `gmail_mcp_reply_g07_screen_blocks_search_before_provider_entry`,
  `gmail_mcp_oauth_g07_screen_frozen_search_through_local_and_wire`,
  `gmail_mcp_policy_live_schema_drift_disables_without_business_call`,
  `vault_authoring_gmail_mcp_examples`, `vault_authoring_gmail_mcp_editor_captures_all_seven_samples`,
  `vault_workflow_mcp_` and `calendar_mcp_oauth_exact_grants_in_both_connection_orders`.
  Assert the sealed effect's
  `input["arguments"]` in [gmail_tests.rs](../../../src/application/workflow/sample/gmail_tests.rs).
  Run the shared browser gate and these checks.

```sh
python3 scripts/integration-boundary.py
python3 scripts/check-integration-docs.py
python3 scripts/workflow-sample-boundary.py
node --test scripts/tests/workflow-samples.mjs
```
