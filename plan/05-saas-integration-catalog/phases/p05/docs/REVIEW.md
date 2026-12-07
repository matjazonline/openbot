# Phase p05 Review Record: Integration, Verification, and Operations

## Round Summary

| Round | Note ID | Snapshot Digest | Base Commit | Verdict | Findings (Crit / High / Med / Low) |
| --- | --- | --- | --- | --- | --- |
| `IC-P05-B1-R1` | `IC-P05-B1-R1-N1` | `e7b2ea31314948a2695c301de49eccad8e00d266a16aba0fd64ace5cdb8150ae` | `56f108ab3176643562a2a0be45fcd6cd8b8150ec` | **FAIL** | `0 / 1 / 2 / 1` |
| `IC-P05-B1-R2` | `IC-P05-B1-R2-N1` | `c040f6a5ab7cfa3f285e0a368ab38b8a72bb3161b078e0f93998b474b19e9c35` | `56f108ab3176643562a2a0be45fcd6cd8b8150ec` | **PASS** | `0 / 0 / 0 / 0` (F1–F4 fixed) |

---

## Review Note: `IC-P05-B1-R1-N1`

- **Batch:** `IC-P05-B1` (Batches `05A` + `05B` of `plan/05-saas-integration-catalog/05-integration-verification-and-operations.md`)
- **Reviewer:** Reviewer B (`gemini-4-neon-high`, pre-authorized fallback per `TASK.md`)
- **Verified Frozen Snapshot Digest:** `e7b2ea31314948a2695c301de49eccad8e00d266a16aba0fd64ace5cdb8150ae` (independently verified via `snapshot.sh plan/05-saas-integration-catalog/phases/p05/docs`, base `56f108ab3176643562a2a0be45fcd6cd8b8150ec`)
- **Verified Evidence Manifest:** `plan/05-saas-integration-catalog/phases/p05/docs/logs/IC-P05-B1-R1.evidence.json` (`PASS: 4, NOT EXERCISED: 1, FAIL: 0`; independently verified via `check-evidence.py`)
- **Independent Static Checks Re-run:** `python3 scripts/check-integration-docs.py` (PASS), `python3 scripts/integration-boundary.py` (PASS), `cargo fmt --all -- --check` (PASS), `git diff HEAD --check` (PASS)
- **Verdict:** **FAIL** (`0 Critical / 1 High / 2 Medium / 1 Low` — 3 blocking findings in `catalog_e2e_tests.rs`, 1 low/non-blocking documentation & handoff accuracy finding)

### Positive Verification Highlights
- **Hostile OpenAPI & SSRF suite (`05A.2`):** `catalog_e2e_hostile_openapi_and_ssrf_fail_closed_bounded` (`src/adapters/persistence/workflow/vault_tests/catalog_e2e_tests.rs:744-941`) genuinely exercises cyclic `$ref` loops, YAML anchor/alias bombs, header injection (`Authorization`, `Cookie`, `X-Api-Key` stripped by `parse_spec` and rejected by `compile_operation_request`), cross-origin `servers` pinning, private/metadata IP refusal in `GuardedSpecFetcher::new(HttpDestinationPolicy::default())`, HTTP 302 redirect-to-metadata refusal, and >2 MiB streaming cap enforcement through the real `GuardedSpecFetcher::fetch_bytes` path (`src/adapters/integrations/spec_import.rs:70-164`).
- **Competing OAuth single-flight refresh (`05A.3`, part 1):** `catalog_e2e_competing_oauth_refresh_and_concurrent_grant_revocation` (`catalog_e2e_tests.rs:1015-1042`) synchronizes 4 concurrent tasks behind `tokio::sync::Barrier::new(4)` against an expired `StrictRotating` HubSpot OAuth token and proves all 4 succeed with the refreshed token while `TokenServer` receives exactly `1` upstream refresh call.
- **Production docs vs `src/infra/config.rs` & `HttpConnectionOperationSpec`:**
  - Every environment variable documented in `docs/vault-integrations.md:72-84` and `docs/deploy.md:983-997` (`GOOGLE_OAUTH_CLIENT_*`, `INTEGRATION_{GOOGLE,MICROSOFT,HUBSPOT,LINEAR,NOTION,GITHUB}_CLIENT_{ID,SECRET}`, `MCP_DIRECTORY_URL`, `APP_DOMAIN_NAME`, `CREDENTIAL_ENCRYPTION_*`, `AUTH_ATTEMPT_SECRET`, `RUST_LOG`) is genuinely read in `src/infra/config.rs:274-392`, `src/infra/setup.rs`, or `src/adapters/persistence/credentials/mod.rs`. No nonexistent config keys or unperformed startup validations are promised in `docs/`.
  - All 6 service extraction gates and local links in `docs/vault-integrations.md` pass `scripts/check-integration-docs.py`.
  - `docs/blueprints.md:128,350-370` and `src/application/blueprint/docs_fields_tests.rs:87` accurately sync all 12 fields of `HttpConnectionOperationSpec` (`src/application/blueprint/document/mod.rs:177-191`) and fixed the real regression caught during the full test run.
- **Honest verification reporting:** Missing host prerequisites (`node_modules`, `integrations/cloudroom-plugin/node_modules`, `rg`, Docker daemon, Linux `netns`) are explicitly recorded as `NOT EXERCISED` in both `HANDOFF.md` and `IC-P05-B1-R1.evidence.json` without claiming full CI verification.
- **Preserved pre-existing workspace files (`IC-PWI-004`):** `output/website-previews/v2-smb-brand-editorial.png` and `website/*` were not touched.

### Numbered Findings

#### F1 [High — Blocking] — `05A.1` zero-trust non-leakage test does not exercise agent prompts, thread messages, workflow return payloads, or tracing audit logs (`messages` and `interactive_callback_audits` scans are vacuous)
- **Locations:**
  - `src/adapters/persistence/workflow/vault_tests/catalog_e2e_tests.rs:609-738` (`catalog_e2e_zero_trust_non_leakage_across_hubspot_stripe_and_openapi`)
  - `src/application/integrations/execute.rs:157-172` (structured `credential.used` / `tool.call` audit logs referenced by `COORDINATION.md` notice `05IC-C002 / r1`)
- **Plan Criterion:** `05A.1` / `plan/05-saas-integration-catalog/05-integration-verification-and-operations.md:20-23` ("Run an end-to-end workflow using HubSpot (OAuth), Stripe (API key), and an imported OpenAPI tool -> assert no token, refresh token, or API key appears in agent prompts, thread messages, workflow outputs, Blueprint exports, or audit logs.")
- **Issue:**
  1. **Agent prompts and thread messages are never produced or inspected:** Test 1 only runs three standalone `HttpRuntime::run` invocations (`hubspot`, `stripe`, `list_invoices`). It never executes an agent step against a scripted LLM (compare `src/adapters/persistence/workflow/vault_gmail_journey.rs:271-335`) and never creates/posts any thread message. Consequently, `SELECT count(*) FROM messages AS t WHERE to_jsonb(t)::text LIKE $1` (`catalog_e2e_tests.rs:690-691`) and `interactive_callback_audits` (`catalog_e2e_tests.rs:726-727`) scan tables containing **zero rows** produced by this test — a vacuous assertion that proves nothing about agent prompts or thread messages.
  2. **Returned workflow outputs are discarded:** Lines 610–659 match `WorkflowHandlerOutcome::Completed(Ok(_))` and discard the `Ok(output)` values without inspecting them directly, and lines 688–736 never assert that `workflow_action_receipts` or `binding_audit_events` actually contain non-zero rows prior to the sentinel scan.
  3. **Structured tracing audit logs are never captured:** `COORDINATION.md` notice `05IC-C002 / r1` specifically designates `AuthenticatedExecution::execute`'s `credential.used` / `tool.call` events (`src/application/integrations/execute.rs:157-172`) for Phase 05 verification, yet Test 1 installs no scoped `tracing` subscriber to verify those audit log records were emitted and contain zero secret sentinels.
- **Required Fix:**
  - Extend `catalog_e2e_zero_trust_non_leakage_across_hubspot_stripe_and_openapi` to:
    1. Run an actual agent/workflow path that feeds workflow HTTP output into an agent prompt (e.g., via `scripted_llm` + `WorkflowEngine`, or agent step producing a thread message in `messages`), and assert non-empty captured LLM prompt(s) and non-zero `messages` rows contain none of the four sentinels.
    2. Inspect the returned `WorkflowHandlerOutcome::Completed(Ok(output))` payloads directly for zero sentinel leakage, and assert non-zero row counts in `workflow_action_receipts` and `binding_audit_events` before scanning them.
    3. Install a scoped `tracing` capture layer/subscriber around the executions, assert at least one `credential.used` and `tool.call` audit event was captured, and assert zero sentinel bytes appear in any captured audit log record.

#### F2 [Medium — Blocking] — `05A.3` grant-revocation concurrency test swallows racing task panics/errors and runs `HttpRuntime` only sequentially after revocation
- **Locations:**
  - `src/adapters/persistence/workflow/vault_tests/catalog_e2e_tests.rs:1064-1106` (`catalog_e2e_competing_oauth_refresh_and_concurrent_grant_revocation`)
  - `src/application/integrations/execute.rs:90-134` (`AuthenticatedExecution::prepare` double-resolve check before dispatch)
- **Plan Criterion:** `05A.3` / `plan/05-saas-integration-catalog/05-integration-verification-and-operations.md:31-32` ("Revoking a vault grant concurrently with step execution prevents credential injection and surfaces a clean `ConnectAppCard` / refusal.")
- **Issue:**
  1. Line 1084 discards `_race_res` (`let (revoke_res, _race_res) = tokio::join!(revoke_task, resolve_task);`) without unwrapping the `JoinError` (so a panic inside `resolve_task` would pass silently) or verifying that any `Err` outcome is a clean refusal free of secret bytes.
  2. The barrier race (lines 1064–1085) only races `revoke_use_grant` against bare `vault.resolve(&inv, &ctx)`, while `HttpRuntime::run(&s.kind, &s.claim)` (lines 1088–1105) executes **sequentially after** revocation has already committed. That does not prove concurrent revocation during step execution (e.g., racing `revoke_use_grant` against `HttpRuntime::run`, or gating inside `prepare_http` so `AuthenticatedExecution::prepare`'s post-prepare re-check at `execute.rs:119-120` blocks `PreparedBusinessCall::call()` from injecting credentials).
  3. Line 1098 matches `WorkflowHandlerOutcome::Completed(Err(_))` without asserting that the refusal error payload leaks zero secret sentinels (`hs_refreshed_single_flight_tok`, `hs_refresh_rotated_tok`).
- **Required Fix:**
  - Race `revoke_use_grant` concurrently with actual step execution (`HttpRuntime::run` — or synchronize revocation inside a `prepare_http` barrier so the post-prepare re-check prevents `PreparedBusinessCall::call()` from executing after revocation).
  - Unwrap all spawned `JoinHandle`s (never discard `_race_res`), assert every refusal/error is well-formed and contains zero secret bytes, and verify `transport.calls` never executes with a revoked grant.

#### F3 [Medium — Blocking] — `05A.4` Blueprint portability test omits a catalog connector and `guarded_http` check does not exercise the new Plan 05 outbound adapter clients
- **Locations:**
  - `src/adapters/persistence/workflow/vault_tests/catalog_e2e_tests.rs:1132-1393` (`catalog_e2e_blueprint_portability_and_guarded_http_zero_egress`)
  - `src/adapters/integrations/catalog.rs:27-100` (`GuardedMcpDirectoryFetcher`)
  - `src/adapters/integrations/oauth_engine.rs:57-135` (`OAuthHttpClient`)
  - `src/adapters/integrations/gateways/mod.rs:326-355` (`ExternalConnectorGateway`)
- **Plan Criterion:** `05A.4` / `plan/05-saas-integration-catalog/05-integration-verification-and-operations.md:33-36` ("Export a department using catalog connectors + OpenAPI operations -> import into a second company -> verify slots bind cleanly without carrying credentials. Verify all new outbound paths respect `guarded_http` and Plan 01's sandbox zero-egress wall.")
- **Issue:**
  1. Company A registers and exports only a single `static-bearer` OpenAPI connection (`crm-openapi` on `https://api.crm-portable.example`, lines 1144–1238), with **no first-party catalog connector** (such as `stripe` or `hubspot`) included in the exported department and rebound in Company B.
  2. Part 4 (lines 1360–1392) tests `guarded_http::client` and `validate_https_public_origin` directly rather than exercising the new Plan 05 outbound adapter clients (`GuardedMcpDirectoryFetcher`, `OAuthHttpClient`, `ExternalConnectorGateway`) against private/metadata/reserved-memory origins (`https://memory-internal.example:8443`, `https://169.254.169.254`, `https://10.0.0.5`).
- **Required Fix:**
  - Include a first-party catalog connector (e.g., a `stripe` or `hubspot` HTTP connection with vault binding and a department procedure/operation referencing it) alongside the OpenAPI connection in Company A's Blueprint export, verify Company B imports both slots unbound with zero Company A credentials and binds Company B's own vault accounts cleanly.
  - Directly exercise `GuardedMcpDirectoryFetcher`, `OAuthHttpClient`, and `ExternalConnectorGateway` with `HttpDestinationPolicy::default().reserving("https://memory-internal.example:8443")` against private/loopback/metadata/reserved origins and assert all refuse closed.

#### F4 [Low — Non-blocking] — Inaccurate env var summary in `HANDOFF.md:24` and minor omission (`OPTIONS`) in `docs/blueprints.md:363`
- **Locations:**
  - `plan/05-saas-integration-catalog/phases/p05/docs/HANDOFF.md:24`
  - `docs/blueprints.md:363` vs `src/application/integrations/destinations.rs:76-97`
  - `docs/vault-integrations.md:250-259`
- **Issue:**
  1. `HANDOFF.md:24` claims the documentation update added `INTEGRATIONS_MCP_DIRECTORY_URL`, `INTEGRATIONS_MCP_DIRECTORY_ENABLED`, and five `INTEGRATIONS_BRIDGE_*` env vars (`INTEGRATIONS_BRIDGE_ENABLED`, `INTEGRATIONS_BRIDGE_BASE_URL`, `INTEGRATIONS_BRIDGE_API_KEY`, `INTEGRATIONS_BRIDGE_CALLBACK_SECRET`, `INTEGRATIONS_BRIDGE_TIMEOUT_SECS`). None of those 7 env vars exist in `src/infra/config.rs` or in `docs/` (the actual `docs/` diff accurately documents only `INTEGRATION_{GOOGLE,MICROSOFT,HUBSPOT,LINEAR,NOTION,GITHUB}_CLIENT_{ID,SECRET}` and `MCP_DIRECTORY_URL`). Please correct this summary in `R2` `HANDOFF.md` so the phase record is factual.
  2. `docs/blueprints.md:363` lists `method` as `GET`, `POST`, `PUT`, `PATCH`, `DELETE`, `HEAD`, omitting `OPTIONS` even though `HttpMethodPolicy::parse` (`src/application/integrations/destinations.rs:86-97`) and `GeneratedConnectionOperation::validate` accept `OPTIONS`.
  3. Optional polish: consider adding `catalog_e2e_` to the "Implemented verification commands" list in `docs/vault-integrations.md:253-259` alongside `integration_portability_`, `integration_service_contract_`, and `vault_google_e2e_`.

---

## Review Note: `IC-P05-B1-R2-N1`

- **Date / Stage:** `2026-12-07` — Correction recheck (`IC-P05-B1-R2`) for `IC-P05-B1-R1` findings `F1`–`F4`
- **Batch:** `IC-P05-B1` (Batches `05A` + `05B` of `plan/05-saas-integration-catalog/05-integration-verification-and-operations.md`)
- **Reviewer:** Reviewer B (`gemini-4-neon-high`, pre-authorized fallback per `HANDOFF.md`)
- **Worktree / Branch / Base / HEAD:** `/Users/mac02/dev/openbot`, `main`, base `56f108ab3176643562a2a0be45fcd6cd8b8150ec`, HEAD `56f108ab3176643562a2a0be45fcd6cd8b8150ec`
- **Verified Frozen Snapshot Digest:** `c040f6a5ab7cfa3f285e0a368ab38b8a72bb3161b078e0f93998b474b19e9c35` (independently verified via `snapshot.sh plan/05-saas-integration-catalog/phases/p05/docs`)
- **Verified Evidence Manifest:** `plan/05-saas-integration-catalog/phases/p05/docs/logs/IC-P05-B1-R2.evidence.json` (`PASS: 2, NOT EXERCISED: 1, FAIL: 0`; independently verified via `check-evidence.py --expect-artifact c040f6a5ab7cfa3f285e0a368ab38b8a72bb3161b078e0f93998b474b19e9c35`)
- **Coordination Freshness:** Fresh — `plan/05-saas-integration-catalog/COORDINATION.md` (Rev 5) matches pinned `logs/coordination-rev5.md` with zero diff; active notices `IC-PWI-001`–`IC-PWI-005` and `05IC-C001 / r1`–`05IC-C004 / r1` remain satisfied.
- **Files & Contracts Inspected (Delta Since R1):**
  - `src/adapters/persistence/workflow/vault_tests/catalog_e2e_tests.rs` (lines `85-240`, `435-1131`, `1340-1595`, `1601-2071`)
  - Supporting production/test contracts cross-checked: `src/adapters/persistence/workflow/vault_tests/execution.rs:15-105`, `src/application/integrations/execute.rs:85-155`, `src/adapters/integrations/gateways/mod.rs:250-410`
  - `docs/blueprints.md:345-390` and `git diff HEAD -- docs/blueprints.md`
  - `docs/vault-integrations.md:240-270` and `git diff HEAD -- docs/vault-integrations.md`
  - `plan/05-saas-integration-catalog/phases/p05/docs/HANDOFF.md` and `logs/p05-r2-all-checks.txt`
- **Checks Executed Independently by Reviewer B:**
  - `python3 scripts/check-integration-docs.py` — **PASS**
  - `python3 scripts/integration-boundary.py` — **PASS**
  - `cargo fmt --all -- --check` — **PASS**
  - `git diff HEAD --check` — **PASS**
  - `DATABASE_URL=postgres://localhost:5432/open_bots_05p05_verify TEST_DATABASE_URL=postgres://localhost:5432/open_bots_05p05_verify SQLX_OFFLINE=true cargo test --locked --offline --lib -- catalog_e2e_ blueprint_docs_fields_` — **PASS** (`6/6` in `3.23s`, log saved at `logs/reviewer-r2-focused-tests.txt`)
- **Retained R2/R1 Evidence Inspected (Not Re-run by Reviewer B):**
  - `logs/p05-r2-all-checks.txt`: `integration-boundary.py` unit tests (`22/22` PASS), `workflow-sample-boundary.py` (PASS), 2 MiB `stack-budget.sh` on `catalog_e2e_ blueprint_docs_fields_` (`6/6` PASS in `3.96s`), `source_modules` (`8/8` PASS), `sqlx prepare --check` (PASS), offline `cargo check --all-targets` (PASS), offline `cargo clippy --all-targets -- -D warnings` (PASS), `trail build` (PASS).
  - R1 retained full-suite baseline (`logs/p05-static-gates.txt`, `logs/p05-build-sqlx-clippy.txt`, `logs/p05-full-cargo-test.txt`, `logs/p05-post-fix-and-budgets.txt`, `logs/p05-final-post-fix-sanity.txt`) remains valid because R2 touched zero production Rust or SQL files.
- **Explicitly Unexercised / Host-Unavailable Gates (`NOT EXERCISED`):**
  - `./scripts/check.sh` gates requiring host-absent prerequisites remain explicitly declared `NOT EXERCISED` (required in CI): `node_modules` (Tailwind CSS build, Playwright browser tests), `integrations/cloudroom-plugin/node_modules` (8 `cloudroom_*` tests), `rg` (`scripts/transport-boundary-check.sh`), Docker daemon, and Linux `netns` (`scripts/test-network-isolation.sh`).
- **Outcome / Verdict:** **PASS** for frozen snapshot digest `c040f6a5ab7cfa3f285e0a368ab38b8a72bb3161b078e0f93998b474b19e9c35` (`0` open blocking or non-blocking defects; all four R1 findings `F1`–`F4` verified fixed).

### Finding Dispositions (`IC-P05-B1-R2`)

- **F1 [High — Blocking] — FIXED** (`IC-P05-B1-R2-N1`)
  - **Evidence:** `src/adapters/persistence/workflow/vault_tests/catalog_e2e_tests.rs:690-1131`
  - **Verification:** `catalog_e2e_zero_trust_non_leakage_across_hubspot_stripe_and_openapi` now executes a live 2-step `HubSpot OAuth (http.request) -> agent.run (scripted_llm)` workflow through `WorkflowEngine::for_tests_with_integrations` + `drive_run` (`735-857`), verifies committed `workflow_executions` outputs (`hs-contact-1`, `Summary for hs-contact-1`), inspects the captured LLM prompt (`llm.observed()` len `1`, contains `hs-contact-1`, `937-944`), posts the agent summary into a real desk/thread/message in `messages` (`947-986`), inspects returned Stripe (`cus_123`, `868-875`) and OpenAPI (`inv_456`, `894-901`) `Completed(Ok(out))` JSON payloads directly, captures structured tracing logs via `LogCapture` (`90-118`, `851-906`) asserting both `credential.used` and `tool.call` events were emitted (`996-1000`) with zero sentinel bytes (`1076-1079`), and asserts company-scoped `total > 0` non-vacuity across all 7 tables populated by the test (`messages`, `workflow_runs`, `workflow_executions`, `workflow_action_intents`, `workflow_action_dispatches`, `workflow_action_receipts`, `workflow_run_events`, `1017-1056`) before scanning all 9 tables (`1085-1129`). (`binding_audit_events` is only populated by messaging-transport bindings in `src/adapters/persistence/integration/binding.rs`, not vault grants, so scanning it for zero leaks without requiring `> 0` rows is accurate. Minor non-blocking wording note: `HANDOFF.md:31` says "10 tables" where the loop scans 9 tables after dropping vacuous `interactive_callback_audits`.)

- **F2 [Medium — Blocking] — FIXED** (`IC-P05-B1-R2-N1`)
  - **Evidence:** `src/adapters/persistence/workflow/vault_tests/catalog_e2e_tests.rs:1442-1595` (cross-checked against `src/adapters/persistence/workflow/vault_tests/execution.rs:96-99` and `src/application/integrations/execute.rs:85-136`)
  - **Verification:** `catalog_e2e_competing_oauth_refresh_and_concurrent_grant_revocation` now spawns live `HttpRuntime::run` backed by `LocalIntegrationGateway` + `AuthenticatedExecution` + `ScriptedTransport` (`Delivery::Wait { started, release }`), pauses inside `prepare_http` (`started.notified()` with 10s timeout), revokes the vault grant mid-step via `gateway.revoke_use_grant`, releases `prepare_http`, and proves `AuthenticatedExecution::prepare`'s post-prepare re-check (`execute.rs:119-124`) aborts before `PreparedBusinessCall::call()`. The spawned `JoinHandle` is unwrapped (`1508-1510`), `WorkflowHandlerOutcome::Completed(Err(_))` and zero secret leakage (`hs_refreshed_single_flight_tok`, `hs_refresh_rotated_tok`) are asserted on both the mid-step race and subsequent post-revocation claim (`1511-1574`), `transport.calls == 0` is verified, and recovery `ConnectAppCard` rendering is asserted secret-free (`1576-1595`).

- **F3 [Medium — Blocking] — FIXED** (`IC-P05-B1-R2-N1`)
  - **Evidence:** `src/adapters/persistence/workflow/vault_tests/catalog_e2e_tests.rs:1633-2070` (cross-checked against `src/adapters/integrations/gateways/mod.rs:257-278,328-352`)
  - **Verification:** Company A now registers and exports both a first-party `stripe` catalog connector (`stripe-billing` + `stripe.list_customers` preset, `1633-1716`) and the OpenAPI connection (`crm-openapi` + `list_deals`/`create_deal`, `1718-1808`), both vault-bound. Exported Blueprint YAML carries both slots/operations with zero secrets (`1818-1827`), Company B plans and applies cleanly with both slots unbound (`!secret_set`) and operations intact (`1829-1916`), and Company B binds independent `stripe` and `static-bearer` vault accounts cleanly (`1917-1988`). Part 4 (`1989-2070`) directly exercises `guarded_http::client`, `GuardedMcpDirectoryFetcher::fetch_index`, `OAuthHttpClient::post_token_form`, and `ExternalConnectorGateway::{new, discover_actions}` with `HttpDestinationPolicy::default().reserving("https://memory-internal.example:8443")` across all 8 blocked loopback/RFC1918/metadata/reserved origins (confirming both `pinned_gateway_origin` refusal at construction and `guarded_http::client` refusal at egress on `memory-internal.example:8443`) plus `validate_https_public_origin`.

- **F4 [Low — Non-blocking] — FIXED** (`IC-P05-B1-R2-N1`)
  - **Evidence:** `plan/05-saas-integration-catalog/phases/p05/docs/HANDOFF.md:39`, `docs/blueprints.md:363`, `docs/vault-integrations.md:256,260`
  - **Verification:** `HANDOFF.md` now lists only the exact environment variables read by `src/infra/config.rs`, `src/infra/setup.rs`, and `src/adapters/persistence/credentials/mod.rs`; `docs/blueprints.md:363` includes `OPTIONS` in `http_operation.method`; and `docs/vault-integrations.md:256,260` includes `catalog_e2e_` in the implemented verification commands list.
