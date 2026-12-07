# Phase p04 Handoff — `IC-P04-B1-R2`

- **Plan phase:** `plan/05-saas-integration-catalog/04-in-chat-connect-cards-and-authoring-ui.md`
- **Base commit:** `56f108ab3176643562a2a0be45fcd6cd8b8150ec`
- **Snapshot digest:** `677add8152c880b13bea41a987aaa3665487189fd4c85c347fcc233943da342e`
- **Evidence manifest:** `logs/IC-P04-B1-R2.evidence.json`
- **Coordination revision:** Revision 4 (`logs/coordination-rev4.md`)

## R2 Remediations for `IC-P04-B1-R1-N1` (`F1`–`F5`)

1. **`F1` [Critical] — Authoritative `proposal_id` validation (`src/adapters/http/routes/ui_vault_cards.rs`):**
   - Added `verify_proposal_binding` loading `integration_bindings.proposal(&owner, proposal_id)` and strictly enforcing `proposal.company == company.id`, `proposal.app == app_id`, and `proposal.destination == pinned_origin` BEFORE rendering on `GET /ui/profile/vault/connect` & `GET /ui/profile/vault/request-secret` and BEFORE `create_static_account` / `confirm` on `POST` (eliminating both consent spoofing and orphaned vault accounts).
   - Consent screens render the authoritative `proposal.company_name`, `proposal.app`, and `proposal.destination`.
   - Verified via new negative DB tests for mismatched destination, mismatched app, and cross-company `proposal_id`.
2. **`F2` [High] — Run/desk/thread authorization & waiting-row pre-check (`src/adapters/persistence/workflow/association.rs`, `src/infra/workflow/services.rs`, `src/adapters/http/routes/ui_vault_cards.rs`):**
   - Added `WorkflowServices::authorize_run_event_resume` verifying active person membership, run ownership inside `company`, `ManagementTarget::Root` for company-scoped runs, and `authorize_run_association` for desk/room/direct-thread runs.
   - Enforced run authorization before creating vault accounts, confirming grants, or inserting events, and verified a matching active `workflow_waits` row exists BEFORE calling `WorkflowWaits::record_event` (preventing event-queue DoS flooding).
   - Verified via negative DB test proving a plain company member without access to a private desk's parked run is refused with zero `workflow_wait_events` rows inserted.
3. **`F3` [High] — Unified custody check in `http_tool` and `native_mcp_tool_source_live` (`src/adapters/persistence/agent_publication/tools.rs`, `migrations/20260817000000_init_schema.sql`):**
   - Enforced `http_connection_operations` lookup (`FOR SHARE` via `locks.sql`) inside `http_tool` itself (covering publication, `native_only` publication, and runtime `check_source_with_locks_on`) and inside `public.native_mcp_tool_source_live` `WHEN 'http'`.
   - Verified via new DB test `vault_binding_agent_runtime_and_native_broker_refuse_post_publication_vault_attach_on_manual_http_tool`.
4. **`F4` [High] — Native `/ui` Mailbox/Rooms card rendering & OAuth resume session preservation (`src/domain/entities/transport/interactive.rs`, `src/adapters/http/pages/mailbox.rs`, `migrations/20260817000000_init_schema.sql`, `src/adapters/http/routes/ui_vault_cards.rs`, `src/adapters/http/routes/ui_vault_connect.rs`):**
   - Added `InteractivePrompt::encode_in_app_card` / `decode_in_app_card` and wired `render_chat_integration_card` directly into `unrestricted_message_bubble` in `src/adapters/http/pages/mailbox.rs` exclusively for outbound `Agent` / `System` messages (never decoding untrusted human/inbound payloads).
   - Added short-lived user-bound `connect_card_sessions` table + `GET /ui/profile/vault/connect-sessions/{session_id}` query-free `SafeReturnTarget` preserving `company_id`, `app_id`, `destination`, `scopes`, `proposal_id`, `run_id`, and `correlation` across OAuth redirects, with `"Continue to confirm & resume"` link on `ui_vault_connect::status`.
   - Verified both `/ui` Mailbox bubble rendering (agent vs. spoofed human) and OAuth connect-session round-trip (owner vs. wrong user 404) in DB tests.
5. **`F5` [Medium] — `/ui/integrations` wizard & static-connect fixes (`src/adapters/http/routes/ui_integrations.rs`, `src/adapters/http/pages/integrations.rs`, `src/adapters/http/auth_admission.rs`):**
   - `spec_preview` propagates internal/DB errors via `?` and returns `200 OK` inline `role="alert"` fragments for user-facing validation/SSRF/parse errors so HTMX 2.0.4 swaps them cleanly without leaking raw DB errors.
   - Added SHA-256 `spec_digest` binding between `spec_preview` and `spec_commit`, returning `409 Conflict` on remote/form spec mutation (TOCTOU protection).
   - Removed HTML5 `required` from `approved_origin` so existing-connection imports work cleanly.
   - First-party static-auth connectors (e.g., `stripe`) now save under their registered manifest `AppId` (validated against `manifest.allowed_origins`), and `POST /ui/integrations/static-connect` is registered under `Kind::Credential` in `auth_admission.rs`.

## Verification Summary (`IC-P04-B1-R2`)
- `cargo fmt --all -- --check` & `git diff --check`: **PASS**
- `scripts/integration-boundary.py` + `scripts/tests/integration-boundary.py` (22 tests): **PASS**
- Fresh DB `sqlx migrate run` (`open_bots_05p04_verify` & `open_bots_05p04_verify_test`): **PASS**
- Focused + negative (`F1`–`F5`) + UI hygiene + Slack/Teams + `integration_connect_` + `vault_binding_` + `spec_import_` suite: **59/59 PASS**
- `cargo test --test source_modules`: **8/8 PASS**
- `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`: **PASS**
- `SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings`: **PASS**
- `trail build`: **PASS**
- Host Playwright browser E2E: **NOT EXERCISED** (host lacks `node_modules` / Playwright).
