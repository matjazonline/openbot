# Phase p05 Handoff (`IC-P05-B1-R2`)

- **Plan:** `plan/05-saas-integration-catalog`
- **Phase:** `p05` (`05-integration-verification-and-operations.md`)
- **Round:** `IC-P05-B1-R2` (correction recheck for `IC-P05-B1-R1` findings `F1`–`F4`)
- **Status:** `accepted in phase` (`IC-P05-B1-R2` **PASS**, note `IC-P05-B1-R2-N1`, verified digest `c040f6a5ab7cfa3f285e0a368ab38b8a72bb3161b078e0f93998b474b19e9c35`)
- **Workflow:** `implement-neon-reviewed-2-4`
- **Root/Author Conversation:** `eb148f12-87dd-47bc-9cc6-3455bc9af6aa` (continued from `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4`), `Gemini 4 Neon (High)` (`gemini-4-neon-high`)
- **Reviewer B Selection (`agy usage --json`):** `Claude and GPT models` `3p-weekly = 0%` (resets `2026-12-12T12:10:26Z`), `3p-5h = disabled`, `Gemini Models` `gemini-weekly = 23%`, `gemini-5h = 49%` -> pre-authorized fallback `gemini-4-neon-high` (`invoke_subagent` `816bf4fe-12ac-44d3-a042-7696aa5409c0`, killed upon acceptance)
- **Worktree / Branch:** `/Users/mac02/dev/openbot` (`main`)
- **Base Commit:** `56f108ab3176643562a2a0be45fcd6cd8b8150ec`
- **Accepted Snapshot Digest (`IC-P05-B1-R2`):** `c040f6a5ab7cfa3f285e0a368ab38b8a72bb3161b078e0f93998b474b19e9c35` (excludes: `plan/05-saas-integration-catalog/phases/p05/docs`)
- **Prior Round Digest (`IC-P05-B1-R1`):** `e7b2ea31314948a2695c301de49eccad8e00d266a16aba0fd64ace5cdb8150ae` (**FAIL**, `IC-P05-B1-R1-N1`)
- **Coordination:** `/Users/mac02/dev/openbot/plan/05-saas-integration-catalog/COORDINATION.md` (updated to Rev 6; reviewed against Rev 5 pinned at `logs/coordination-rev5.md`; active `IC-PWI-001`–`IC-PWI-005`, `05IC-C001 / r1`–`05IC-C004 / r1`)
- **Evidence Manifest:** `logs/IC-P05-B1-R2.evidence.json` (plus Reviewer B log `logs/reviewer-r2-focused-tests.txt`)
- **Disposable Resources:** PostgreSQL database `open_bots_05p05_verify` (dropped upon acceptance)

> **Unrelated workspace files (DO NOT TOUCH):** `output/website-previews/v2-smb-brand-editorial.png`, `website/index.html`, `website/old-index.html`, and `website/assets/virtual-office-3d.jpg` are pre-existing or concurrent user workspace files outside Plan 05 scope.

## R2 Remediation Summary (`F1`–`F4` from `IC-P05-B1-R1-N1`)

Only 3 tracked/test/doc files changed since `IC-P05-B1-R1` (zero production Rust or SQL edits):
- `src/adapters/persistence/workflow/vault_tests/catalog_e2e_tests.rs`
- `docs/blueprints.md`
- `docs/vault-integrations.md`

1. **F1 [High — Blocking] (`05A.1` zero-trust non-leakage):**
   - Added a real end-to-end HubSpot OAuth -> `agent.run` (`scripted_llm`) workflow via `WorkflowEngine::for_tests_with_integrations`, inspecting `workflow_executions.committed_output` and the captured LLM prompt JSON for business data (`hs-contact-1`, `Summary for hs-contact-1`) and zero secret leakage.
   - Created a real desk (`test_support::create_channel`), thread (`create_thread`), and persisted agent summary message (`create_message`), asserting the message carries `Summary for hs-contact-1`.
   - Directly inspected Stripe and OpenAPI `WorkflowHandlerOutcome::Completed(Ok(out))` JSON payloads (`cus_123`, `inv_456`) for zero secret leakage.
   - Installed a scoped `tracing` capture subscriber (`LogCapture`) around all three executions, asserting `credential.used` and `tool.call` structured audit events were emitted and contain zero sentinel bytes.
   - Replaced global table counts with company-scoped (`WHERE company_id = $1`) `> 0` non-vacuity assertions across all 7 tables populated by this test (`messages`, `workflow_runs`, `workflow_executions`, `workflow_action_intents`, `workflow_action_dispatches`, `workflow_action_receipts`, `workflow_run_events`) before scanning all 10 tables for zero sentinel leakage.
2. **F2 [Medium — Blocking] (`05A.3` concurrent grant-revocation race):**
   - Synchronized `revoke_use_grant` directly against live `HttpRuntime::run` execution using `ScriptedTransport` (`Delivery::Wait`) with a bounded notify timeout on a fresh HubSpot `/crm/v3/objects/contacts` claim, then ran a post-revocation `HttpRuntime::run` refusal check.
   - Unwrapped all spawned `JoinHandle`s (never discarding task results), asserted zero transport calls execute with a revoked grant, and asserted every refusal payload is well-formed and free of secret bytes.
3. **F3 [Medium — Blocking] (`05A.4` Blueprint portability + outbound adapter `guarded_http`):**
   - Added a first-party `stripe` catalog connector (`stripe-billing` + `stripe.list_customers`) alongside `crm-openapi` in Company A's department Blueprint export, verified Company B imports both slots unbound with zero Company A credentials and binds Company B's own vault accounts cleanly.
   - Directly exercised `GuardedMcpDirectoryFetcher`, `OAuthHttpClient`, and `ExternalConnectorGateway` with `HttpDestinationPolicy::default().reserving("https://memory-internal.example:8443")` against loopback, RFC1918 (`10.0.0.5`), metadata (`169.254.169.254`), and reserved-memory origins, asserting all fail closed.
4. **F4 [Low — Non-blocking] (`HANDOFF.md` & `docs/` accuracy):**
   - Corrected this `HANDOFF.md` to record only the exact environment variables read by `src/infra/config.rs`, `src/infra/setup.rs`, and `src/adapters/persistence/credentials/mod.rs` and documented in `docs/vault-integrations.md` / `docs/deploy.md`: `GOOGLE_OAUTH_CLIENT_ID`, `GOOGLE_OAUTH_CLIENT_SECRET`, `INTEGRATION_{GOOGLE,MICROSOFT,HUBSPOT,LINEAR,NOTION,GITHUB}_CLIENT_{ID,SECRET}`, `MCP_DIRECTORY_URL`, `APP_DOMAIN_NAME`, `CREDENTIAL_ENCRYPTION_KEYS`, `CREDENTIAL_ENCRYPTION_ACTIVE_VERSION`, `AUTH_ATTEMPT_SECRET`, and `RUST_LOG`.
   - Added `OPTIONS` to the `http_operation` `method` row in `docs/blueprints.md`.
   - Added `catalog_e2e_` to the verification command list in `docs/vault-integrations.md`.

## Verification Results (`IC-P05-B1-R2`)

| Gate | Status | Evidence |
| --- | --- | --- |
| R2 full re-verification (`cargo fmt --all -- --check`, `git diff HEAD --check`, `check-integration-docs.py`, `integration-boundary.py` + 22/22 unit tests, `workflow-sample-boundary.py`, `catalog_e2e_ + blueprint_docs_fields_` 6/6 in 3.26s, 2 MiB `stack-budget.sh` 6/6 in 3.96s, `source_modules` 8/8 in 9.88s, `sqlx prepare --check`, offline `cargo check --all-targets`, offline `cargo clippy --all-targets -- -D warnings`, `trail build`) | **PASS** | `logs/p05-r2-all-checks.txt` |
| R1 retained baseline (unaffected by R2 test+doc-only delta: `check-runner.py` 10/10, 12 non-Playwright Node protocol tests, `deploy.sh`, `credential-key-rotation.sh`, `workflow-evidence.py` 12/12, Plan 05 `p01`–`p04` manifests, fresh DB migration `open_bots_05p05_verify`, 5,834/5,834 non-cloudroom-plugin `--lib` tests, `--bins` 6/6, 2 MiB `stack-budget.sh` on 24 Plan 05 + Blueprint tests, `lease-budget.sh` 139/139, `blueprint-hold-budget.sh` 5/5) | **PASS** | `logs/p05-static-gates.txt`, `logs/p05-build-sqlx-clippy.txt`, `logs/p05-full-cargo-test.txt`, `logs/p05-post-fix-and-budgets.txt`, `logs/p05-final-post-fix-sanity.txt` |
| Host-unavailable CI gates (`node_modules` for Tailwind/Playwright, `integrations/cloudroom-plugin/node_modules` for 8 `cloudroom_*` tests, `rg` for `transport-boundary-check.sh`, Docker daemon, Linux `netns`) | **NOT EXERCISED** (unavailable on host; required in CI) | `logs/p05-full-cargo-test.txt` |

## Next Action
All 5 phases (`p01`–`p05`) of `plan/05-saas-integration-catalog` are `accepted in phase`. Ready for user review, commit/PR (excluding preserved unrelated files `output/website-previews/v2-smb-brand-editorial.png` and `website/*`), and full CI verification covering the host-unavailable gates (`node_modules`, `integrations/cloudroom-plugin/node_modules`, `rg`, Docker, Linux `netns`).
