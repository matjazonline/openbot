# 5. Replace the Gmail and Calendar HTTP connectors and verify the release

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Failure to reproduce first

Add `vault_google_e2e_mcp_production_registry`. Construct the application through
`infra/integrations.rs::gateway_with_config` with the real embedded catalogue,
no directory and only login credentials. Assert login remains available while
neither product can connect. The baseline offers the old Google HTTP apps.
With only the new pair assert four configured MCP apps and zero old apps. An
injected registry or manually converted test entry cannot satisfy this test.

## Coordinated switch

1. **Replace registration once.** After batches 1–4 pass their focused proofs,
   replace both JSON definitions in `EMBEDDED_MANIFESTS`
   ([manifests/mod.rs](../../../src/application/integrations/manifests/mod.rs#L687-L730)).
   Delete the HTTP definitions, presets, scopes, send capability, obsolete
   `gmail_registration` fixture helper and direct base-app assumptions. Baseline
   only Gmail and Calendar use prefix `GOOGLE`. Remove that integration prefix,
   `INTEGRATION_GOOGLE_CLIENT_ID` and `INTEGRATION_GOOGLE_CLIENT_SECRET` lookup,
   login fallback and obsolete Google argument at production and test registry
   callers. Keep `GoogleOAuthConfig`, `GOOGLE_OAUTH_CLIENT_ID`,
   `GOOGLE_OAUTH_CLIENT_SECRET`, `user.rs::{start_google_login,google_callback}`
   and the sign-in callback separate. Keep generic transports, unrelated vendor
   config, provider code and the independent private vault. Confirm `serve`,
   catalogue, worker and any other registry consumers resolve the same definitions.

2. **Replace examples and consumers together.** Remove
   `samples/gmail-read-prepare.json` and `samples/gmail-reviewed-send.json`.
   Update `workflow/registry/examples.rs:138`, `workflow/sample/{tests,gmail_tests}.rs`,
   the Gmail journey and zero-effect controls, card and source-picker examples,
   private status, authoring, browser fixtures and sample instructions.
   Verify each of the seven new sources from batches 3 and 4 is importable,
   compiles with real reviewed dependencies and runs with its matching sealed
   scripts. Update the baseline links in this plan to point to the replacement
   definitions and samples at cutover. Keep archived evidence intact.

3. **Retain coverage by purpose.** Inventory with `trail grep` per literal in
   indexed source and the following tracked-file sweep. Review untracked new
   files too. Record every retained hit and why. Distinguish provider setup API
   names, negative assertions, unrelated mail parser fixtures and archives from
   executable legacy uses.

   ```sh
   git grep -nE 'gmail-read_only|gmail-send_and_write|gmail\.googleapis\.com|/gmail/v1/|google_calendar-read_only|google_calendar-events_write|/calendar/v3/|gmail-read-prepare|gmail-reviewed-send|gmail_registration|google-personal|INTEGRATION_GOOGLE_CLIENT_|gmail\.(readonly|send)|google_calendar|gmail\.json' -- src tests samples scripts docs .github .env.example
   ```

   Move generic HTTP policy, method, approval, static injection and URL tests to
   appropriate existing HTTP fixtures. Keep separate Google scope and callback
   tests with real MCP manifests. Inspect `ui_vault_connect/tests`,
   `ui_vault_cards_tests`, `http_authoring_tests`, `integrations/{connect_tests,renewal_tests}`,
   `workflow/vault_tests/{manifest_pack_tests,renewal,native_journeys,shared_runtime}`,
   `mcp_gateway_support`, wire round trips and portability tests. Preserve the
   competing refresh and strict rotation cases. Remove claims that the synthetic
   MCP fixture is the only Google MCP client. Do not remove a conformance family
   to pass an inventory count.

4. **Update operator-facing behavior.** Rewrite [Gmail workflows](../../../docs/gmail-workflows.md)
   for the actual selection and result UI, all examples, independent Calendar,
   account/grant lifecycle and uncertain-action recovery. Update
   [vault integrations](../../../docs/vault-integrations.md), both Google sections in
   [deployment](../../../docs/deploy.md#connected-apps-and-saas-integration-catalog),
   `.env.example`, browser and card copy. Document only the implemented client
   pair, callback, identity requirements, exact product scopes, test-user and
   administrator policy, agent checkbox, API enablement, expected reviewers,
   app availability, permitted audience and data sent to the model. Distinguish
   local revocation from project-wide provider effects. Keep the six service
   extraction gates and CI inventories in `scripts/check-integration-docs.py`.
   Extend the gate to check the new prefix and docs against actual configuration.
   Document [Google's screening requirement](https://developers.google.com/workspace/guides/configure-mcp-security),
   the local rules and known gaps, owner acceptance, denial and recovery, and
   the current Calendar userinfo checks and their race limits. Do not claim
   startup verifies the Google project, toolset or consent screen.

5. **Deploy as one release.** This is a runbook for authorised deployment only.
   Drain old admissions/workers and settle or record outstanding effects before
   reset. Keep ingress closed during a fresh database setup with the single
   `migrations/20260817000000_init_schema.sql`. No backfill, saved binding
   reinterpretation, compatibility alias or dual registry. Use the same image
   and private configuration for web and workers, non-root runtime, existing
   encryption key ring, independent auth/session secrets and HTTPS public base.
   Startup migration uses `src/infra/db.rs` advisory locking. Verify the actual
   service database role can use required tables, triggers and functions, including
   owner consent, grant revocation and action settlement. The baseline migration
   does not provision separate Google roles. Do not assume database-owner tests
   establish deployment grants. Configure outbound access to the pinned Google
   services and OAuth/identity hosts. No directory, internal IP allowance or
   REST business credentials are required. Reconnect, approve and republish
   afresh. Verify identical screening and disclosure versions on web, worker
   and integration service. Run synthetic blocked and clean probes in both
   directions for each product before opening traffic. Check application,
   model, proxy and trace settings and logs for disabled payload capture and
   absent test markers. Record release, policy version, acceptance revision,
   counts and redacted verdicts only. On failure keep traffic closed. Roll back
   only with a matching binary and database reset under operator control.
   Reconcile external effects separately. A database reset never undoes them.

## Integrated acceptance with local providers

Add `vault_google_e2e_mcp_` cases on fresh PostgreSQL with actual router/session
authority, registry and `infra/workflow.rs::compose_tools` wiring, the real guarded
Streamable HTTP client, local token/userinfo endpoints and a synthetic model.
Use the [README fixture rules](README.md#implementation-and-proof-conventions).
Reuse the worker drive pattern from `vault_gmail_journey.rs:246–268`. Capture
the actual request log at the fixture and read native intent, decision, receipt
and rendered result independently. No direct insertion of a ready account,
approved snapshot, selection output, successful decision or final receipt.

1. Log in as a person distinct from the test mailbox identity. Connect both Gmail
   bundles. Install in a managed unit, exercise a different owner, confirm list
   access and review, then confirm the reviewed connection. Publish and bind the
   shipped sources using current selections, activate and start from the real
   manual route. Search → choose T → choose middle B → confirm sender → prepare
   → review the protected write → approve → resume. Verify exactly one server
   draft for B, correct thread/recipient/body, matching receipt and visible
   reference. No send, forward, calendar mutation or unsolicited invitation.
   **G01** Pause both UI and direct JSON between validation and admission. Rebind
   to another approved mailbox with matching IDs and sender. Assert conflict and
   no new work even across stale retries. Replay a committed key and original
   pins while the first connection remains ready and obtain the same run.
   Now reset that connection in place, invalidating saved operations. Deny
   replay and alias with zero new calls or work. Never substitute the new head.
   **G03** Repeat final consent by card. Race cancellation and timeout after POST
   precheck and expiry during vault commit. A closure winner has no usable grant
   or event. A successful confirmation survives response loss and proposal expiry
   with one consumed event and one successor.
2. With Gmail absent run Calendar list, get and availability. Reject one
   booking. Approve a separate no-guest event and match ID, local time and
   notification choice. Introduce a conflict while awaiting another approval.
   Expect zero creates for that request. In reverse connection order on one
   identity, execute the combined reply. One draft contains verified times
   and zone, no event details. Zero booking and invitation calls.
   **G04** Use a synthetic guest and a returned offset different from the original
   zone. Verify owner plus guest in both exact queries, matching elapsed duration
   and one approved event. Hand-author or transmit missing, extra and substituted
   guests with empty omissions and require zero creates. Exercise wrong-case
   OAuth scope echoes at connect and renewal for both products.
   **G06** Change only verified email under the same subject after consent,
   during approval and after the final suggestion. The old calendar stays free
   and readable while the new primary is busy. For cached and renewed credentials
   require fresh matching userinfo at each boundary. No verified slot from a
   failed check, dependent draft or event. Missing proof also stops use. With
   unchanged verified identity and free time expect one slot and approved event.
3. Replay each denial at the production boundary. Login-only setup, unknown
   app, old HTTP binding, cross-product URL, foreign unit, stale owner session,
   revoked grant, unreviewed send, read-only write, changed schema, direct model,
   copied template, malformed receipt, mismatched thread, inaccessible attendee
   and modified approval must fail at the intended stage. Distinguish zero
   pre-entry calls from post-entry uncertainty. Race refresh, revoke, worker
   reclaim and duplicate decisions with controlled barriers.
   **G02** With provider deduplication off, submit both page Rerun and API
   `rerun_of` while each write is blocked, after response loss and after cancel.
   Include unprotected drafts and approved events. Try to approve any unexpected
   booking sibling. Require no new run or decision, exactly one provider effect,
   accurate controls and preserved uncertainty. Verify safe same-key replay and
   an independent fresh confirmed selection separately.
   **G05** Demote only the third-party deciding admin after approval and again
   between final suggestion and create in a separate run. Keep actor, owner and
   alternate reviewer eligible. Expect zero writes versus one for the unchanged
   case. Test redaction and restricted viewers. Keep positive login, other-vendor
   HTTP and unrelated authenticated and connection-owned MCP controls.

4. **G07** For both products reject absent or stale owner and runner acceptance
   at setup and start. Stop the worker on unavailable screening. Block otherwise valid
   MCP inputs and responses, including Calendar guard and combined paths. Block
   an assembled model prompt (zero model calls) and a valid reply containing
   a secret-extraction request (one model call). No downstream review, draft
   or event. Block post-write results separately and require one effect with
   uncertainty, no retry. Inspect telemetry, logs and errors for synthetic
   markers. Compare clean controls in 1 and 2. Verify no new external recipient.

## Focused and final gates

Use the [common commands](README.md#implementation-and-proof-conventions).
Run **new** `gmail_mcp_`, `calendar_mcp_`, `vault_google_e2e_mcp_` and
**existing** `vault_google_e2e_`, `google_vault_callback_`, `google_oauth_`,
`connector_registry_`, `integration_portability_`, `integration_service_contract_`,
`vault_workflow_mcp_`, `workflow_mcp_` and `vault_authoring_gmail_`.
Require all G01–G07 filters in the [acceptance map](README.md#acceptance-map)
and batch lists, including both existing admission replay tests. Run **new**
`vault_google_e2e_mcp_review_races`, `vault_google_e2e_mcp_g06_identity`
and `vault_google_e2e_mcp_g07_screen` for the integrated barriers and controls.
**G08** Repeat the [complete browser recipe](02-connection-and-tool-access.md#exit-evidence)
with a fresh export, both existing producers executing nonzero tests, five
nonempty files and both themes. Require the missing-producer control to fail
before Node. Verify these additional gates.

```sh
python3 scripts/tests/integration-boundary.py
python3 scripts/tests/workflow-sample-boundary.py
scripts/tests/transport-boundary.sh
node --test scripts/tests/workflow-samples.mjs scripts/tests/workflow-runs.mjs
git diff HEAD --check
trail build
trail check
./scripts/check.sh
```

Run the full script once integrated with maintenance access to isolated PostgreSQL,
required extensions, locked dependencies, browser binaries, container runtime and
service prerequisites. It creates a separate test database. Inspect **every**
gate including formatting, locked offline compilation, Clippy, fresh migration,
SQLx metadata, database-backed all-target tests, browser protocols, budgets and
service checks. Report skips and unavailable prerequisites, including Linux-only
checks on other platforms. Rerun affected checks after fixes and the full suite
again for cross-cutting changes. Exit requires passing evidence, no unexplained
legacy hit, and a separate live verdict per product. No results are implied here.

## Separate live acceptance

Outside CI, only with explicit permission for live accounts and writes, use an
isolated deployment, dedicated agent client, approved test users, enabled APIs
and MCP services, valid redirect and test consent configuration. Confirm current
[Google OAuth requirements](https://developers.google.com/identity/protocols/oauth2/web-server)
and [Workspace data policy](https://developers.google.com/workspace/workspace-api-user-data-developer-policy),
app verification and administrator approval where applicable. Use synthetic mail
and events, no real guests. Never store tokens, mailbox content or live personal
identifiers in evidence. Record date, product, endpoint, case counts, sanitized
outcome and any observed contract difference.

Before live use require documented local screening, explicit current owner
and runner acceptance per product and deployment probe and logging evidence above. Confirm
administrator acceptance of this alternative and permitted model data handling.
If unavailable, leave the affected product unverified and disabled. No silent
switch to external screening. For Calendar verify userinfo access with actual
cached and renewed credentials and a matching current primary address. Keep
identity drift and malicious content tests synthetic.

- **Gmail** — verify the advertised four tools and exact grants, select the second
  message of three, approve and inspect Gmail Drafts for the correct thread,
  addressee and submitted text. Compare the returned reference, unchanged Sent
  and absence of send controls. Check read-only refusal and revocation.
- **Calendar** — without Gmail verify a known event and free interval, read-only
  refusal, rejection and one approved guestless event with NONE. Compare ID and
  zoned times with Calendar. Check that no guests were notified.
- **Combined** — reconnect as needed, verify both consent orders and renewal,
  then one scheduling draft with zero event writes. Where access, actual response
  shapes, approval behavior or provider permission is unavailable, state exactly
  which cases remain unverified. Do not claim live acceptance from local results.
