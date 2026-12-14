# Review Record: Fix Connections p02

- **Phase ID:** `p02` (`FXC-P02`)
- **Workflow:** `implement-neon-reviewed-2-4`
- **Authority:** `/Users/mac02/dev/openbot/plan/fix-connections/phases/p02/docs/TASK.md`

(Reviewer B appends dated gate and batch verdicts below.)

---

## Round: `FXC-P02-G1` (Architecture Gate, decision revision `r1`) — 2026-12-13

- **Reviewer:** Reviewer B (`gemini-4-neon-high`, independent review)
- **Target:** `TASK.md` (`FXC-P02-G1`, decision revision `r1`) vs `plan/fix-connections/02-gateway-bridges-mcp-directory-and-connect-cards.md`, `COORDINATION.md` (rev `2`), and live codebase/schema
- **Verdict:** **CHANGES REQUESTED**

### Verification Notes
- Independently verified all 10 `"Phase 04"` `expect(dead_code)` sites (`src/adapters/integrations/catalog.rs`, `gateways/mod.rs`, `spec_import.rs`), `ExternalConnectorGateway`, `McpDirectoryInstaller`, `PostgresVault::revoke`, `PostgresIntegrationBindings`, `HttpConnections`, `McpOperations`, `WorkflowWorker`, `waits.rs`, `wait_commit.rs`, `wait_account_hints.rs`, `decisions.rs`, `workflow/registry/mod.rs`, `ui_vault_cards.rs`, `ui_integrations.rs`, `ui_mcp.rs`, `pages/integrations/catalog.rs`, `pages/mcp.rs`, `pages/mailbox.rs`, `thread/views.rs`, `thread/reads.rs`, `infra/workflow.rs`, `infra/setup.rs`, `scripts/integration-boundary.py`, `scripts/check-integration-docs.py`, and `migrations/20260817000000_init_schema.sql`.
- Core direction (two registered workflow steps, structured `messages.interactive_prompt` rather than body parsing, `workflow_integration_card_waits` recipient enforcement, `ExternalGatewaysConfig` air-gapped defaults, Manager vs Company Admin split, CSRF `WRITE_ROUTES`) is sound, but four concrete blocking seams in D1, D2, and D3 would fail at runtime, break cross-admin governance, or leave authorization/validation gaps if implemented as drafted.

### Findings (Blocking)

1. **`FXC-P02-G1-F1` (D1 — Event wait resume path, route contract, and wakeup plumbing):**
   - **Broken resume path on `Wake::Event`:** D1 parks `integration.request_connect` and `integration.request_secret` as `workflow_waits` rows with `reason = 'event'`. However, when `resume_wait` runs on `Wake::Event(event)` (`src/adapters/persistence/workflow/wait_commit.rs:202-222` → `wait_account_hints::prepare_wake` at `src/adapters/persistence/workflow/wait_account_hints.rs:243-270`), `prepare_wake` only branches on `step_type == "message.ask"` (`prepare_io`) and routes every other event wait to `waits::prepare` (`src/application/workflow/waits.rs:209-216`). `waits::prepare` calls `waits::specification` (`waits.rs:168-208`), which ONLY accepts `"wait.timer"` and `"wait.event"` and requires `deadline`, `event`, and `correlation` inputs. As drafted, resuming either new step will fail with `WaitFailureReason::InvalidOutput` and fail the run.
   - **Route contract mismatch:** D1 says `error` is optional and *"taken on runtime validation failure or wait expiry if supported by wait engine"*. In `wait_commit.rs:459-478`, `expire()` NEVER takes an `error` route (it sets `workflow_waits.state='expired'`, `workflow_runs.state='failed'`, audits `wait_expired`, and escalates `workflow.wait_deadline`), whereas `pending_recovery::settle(..., PendingFailure::InvalidInput)` DOES take an optional `error` route via `recovery::route_pending_failure` (`pending_recovery.rs:154-161`, `recovery.rs:355-395`) when activated. State the exact route contract unambiguously (e.g., `error` optional for park-time `InvalidInput` only; wait expiry expires the wait and fails the run like `wait.event`).
   - **Plumbing discrepancies:** `event_identity` lives in `src/application/workflow/registry/mod.rs:218-241` (not `registry/checks.rs`), and `WorkflowEngine` (`src/infra/workflow.rs:195-213`) does not yet hold `delivery_wakeups` because `init_app_state` (`src/infra/setup.rs:70,150-173`) constructs `delivery_wakeups` *after* `mail::workflow(...)`. D1 must hoist `delivery_wakeups` creation before `mail::workflow` and thread `Option<Arc<Notify>>` into `WorkflowEngineSetup` / `WorkflowWorker` so `park_integration_card` can wake `DeliveryWorker` after commit.

2. **`FXC-P02-G1-F2` (D1 — Card-wait binding integrity, Slack/Teams DM schema & target, in-app message constraints, and park-time app validation):**
   - **Unbound card parameters on resume (`ui_vault_cards.rs`):** `workflow_integration_card_waits` as drafted stores `(company_id, wait_id, run_id, execution_id, recipient_user_id, message_id, prompt_id, event_name, correlation)`, but omits `app_id`, `destination`, `proposal_id`, and (for secret cards) `secret_key`. In `ui_vault_cards.rs`, those values arrive from untrusted query/form parameters (`verify_proposal_binding` only runs when `proposal_id.is_some()`). Without persisting and enforcing `(app_id, destination, proposal_id, secret_key)` on `workflow_integration_card_waits` in `render_connect_consent`, `confirm_connect_and_resume`, `request_secret_page`, `submit_request_secret`, and `record_and_resume_event_wait`, the recipient could tamper with the URL/form (drop `proposal_id`, substitute another app or destination, or supply a mismatched `correlation` / `event_name` on a card-wait run) and still resume the parked workflow. Additionally, when a run has a `workflow_integration_card_waits` row, a mismatched or omitted `correlation` (or wrong `event_name`) must be refused rather than falling back to `authorize_run_event_resume`.
   - **Nonexistent SQL column & wrong delivery target for Slack/Teams DMs:**
     - `participant_identities` (`migrations/20260817000000_init_schema.sql:4373-4393`) has NO `installation_id` column; it joins to `channel_bindings` on `(company_id, transport, namespace)` with `status = 'verified'`.
     - Because `channel_bindings_principal_email_check` (`init_schema.sql:3717-3719`) requires `principal_id IS NULL` for all non-email transports, every Slack/Teams binding has `channel_id IS NOT NULL` and `principal_id IS NULL`. Therefore `NewBindingNotificationDelivery.target` MUST be `AddressTarget::Desk(binding.channel_id)` (not `AddressTarget::Principal(recipient_principal_id)`).
     - Tighten DM exclusivity: verify `external_conversation_kind = 'direct_message'` AND at least one inbound `messages` row on that binding authored by `recipient_principal_id` AND `NOT EXISTS` any inbound `messages` row on that binding authored by another principal (`author_principal_id <> recipient_principal_id`).
   - **In-app `messages` constraints & visibility:**
     - `messages` enforces `messages_content_exact_shape CHECK ((role = 'human') = (content_exact IS NULL))` (`init_schema.sql:4284`); inserting `role = 'system'` MUST bind a non-NULL `content_exact` and obtain `author_principal_id` via `ensure_system_principal_on` (`src/adapters/persistence/participant.rs:450`).
     - Specify `access_level = 0` (`AccessLevel::PUBLIC`) on the system card message so `project_message` (`src/application/use_cases/thread/reads.rs:39-50`) does not restrict/hide the card from a lower-clearance recipient when a higher-clearance run requests their account.
     - Correct the claim that "ONLY the recipient can read it in Mailbox": `principal_direct_can_view` (`init_schema.sql:17776-17793`) permits both `recipient` and `company.user_id` (company owner) to view a person's direct inbox, which makes the `workflow_integration_card_waits` recipient-only check in `ui_vault_cards.rs` strictly necessary even against the company owner.
   - **Park-time `app` & `proposal_id` validation:** `DecisionNotices` (`src/application/workflow/decisions.rs:420-425`) holds no app registry / `IntegrationGateway` reference. Specify explicitly how `park_integration_card` validates that `integration.request_connect`'s `app` is a registered app and resolves `app_display_name` (while respecting `scripts/integration-boundary.py`), and confirm `proposal_id` validation checks `NOT consumed AND expires_at > clock_timestamp()` in addition to `(company, app, destination)`.

3. **`FXC-P02-G1-F3` (D2 — Gateway discovery/import mismatch, missing active operations lookup, and cross-admin disable failure):**
   - **`discover_actions()` cannot feed `import_selected_actions()` and breaks pure-BYOK:** `ExternalConnectorGateway::discover_actions(&self)` (`src/adapters/integrations/gateways/mod.rs:326-403`) takes no API key (returns `[]` whenever env `INTEGRATION_GATEWAY_*_API_KEY` is unset, even if `INTEGRATION_GATEWAY_*_ENABLED=true` and the company connected a BYOK key) AND returns `Vec<CatalogEntry>`, whose `CatalogCapabilityPreview` drops `app_slug`, `path_template`, and `input_schema` required to build `ExternalGatewayAction` / `GatewayActionImport`. Specify a raw action discovery method on `ExternalConnectorGateway` (e.g., `discover_gateway_actions` returning `Vec<ExternalGatewayAction>`, shared with `discover_actions`) AND define explicitly how BYOK discovery works when no operator-level `INTEGRATION_GATEWAY_*_API_KEY` is set (e.g., either invoking discovery via the company's vault-backed connection / explicit admin key, or documenting and enforcing that live discovery uses `INTEGRATION_GATEWAY_*_API_KEY` vs explicit action import).
   - **Missing active `workflow_http_operations` listing for disable:** `import_selected_actions` registers operations via `HttpConnections::register_http_operation` (`gateways/mod.rs:559`), which writes to `workflow_http_operations` and revokes any matching `http_connection_operations` row (`src/adapters/persistence/workflow/http.rs:422-432`). `list_spec_operations` only reads `http_connection_operations`, so using it on disable would pass `[]` and fail to revoke imported gateway operations. Add a company-scoped `HttpConnections` method to list active `workflow_http_operations` names for a connection.
   - **Cross-admin disable & custody boundary (`disable_and_revoke_gateway`):** `disable_and_revoke_gateway` (`gateways/mod.rs:575-620`) requires a full `grant: &UseGrant` (whereas `HttpConnection.credential_source` only exposes `IntegrationReference { account, grant, authorization, grant_revision }`, and `scripts/integration-boundary.py:182` forbids querying `integration_use_grants` outside `src/adapters/persistence/integrations/`) AND calls `self.vault_gateway.revoke_use_grant(owner, grant.id, grant.revision)`. `PostgresVault::revoke` (`src/adapters/persistence/integrations/grants.rs:338-363`) returns `NotFound` if `&grant.owner != owner`. Because `set_http_enabled(..., false)` runs first, a *different* company admin disabling Admin A's gateway will disable the connection, hit `404 NotFound` on grant revocation, and skip revoking both the grant and all imported operations! Design a custody-compliant company-admin binding-grant revocation path inside `src/adapters/persistence/integrations/` (verified against `company_binding(company)` + `binding(company, connection, BindingKind::Http)` and idempotent if already revoked) and adapt `disable_and_revoke_gateway` so *any* company administrator can cleanly disable the connection, revoke its vault grant, and revoke every imported operation.

4. **`FXC-P02-G1-F4` (D3 — Manager vs Admin `/ui/integrations` rendering, HTMX catalog partial, and MCP tool-review wiring):**
   - **Unit manager visibility on `/ui/integrations` and `/ui/integrations/catalog`:** Currently `ui_integrations.rs:183` sets `can_manage = access.membership.administers_company()`, hiding company MCP connections from non-admin unit managers, and `GET /ui/integrations/catalog` (`ui_integrations.rs:222-244`) calls `catalog_results_fragment` without any manager/MCP-directory/unit context. Split `can_administer` (company admin: HTTP connections, spec import, external gateways) from `can_install_mcp` (unit manager via `McpUseCases::unit_choices` returning non-empty units: MCP directory install & managed MCP connections list), and pass the exact same manager + `mcp_directory_configured` + `managed_units` context in BOTH `GET /ui/integrations` and `GET /ui/integrations/catalog`.
   - **Reusing the existing tool-review page & `approve-tools` contract:** The existing `/ui/companies/{company}/mcp-connections/{id}` page (`src/adapters/http/pages/mcp.rs:64-140`, `ui_mcp.rs:198-225`) submits `POST /ui/companies/{company}/mcp-connections/{id}` (`McpUseCases::update`), which does NOT call `McpDirectoryInstaller::approve_reviewed_tools` and does NOT register `workflow_mcp_operations` (`approval_required = true`). Specify explicitly: (a) how the existing tool-review page (and/or `/ui/integrations` MCP section) reaches `POST /ui/integrations/mcp-connections/{connection_id}/approve-tools`; (b) that `McpOperation::validate` (`src/application/workflow/mcp.rs:101-115`) requires tools to exist in `discovered_tools` (populated after "Test connection / Refresh tools" if not present in the directory entry) AND in `tool_grants`; and (c) that `register_mcp_operation` must use the *new* `updated.revision` returned by `approve_reviewed_tools` and inspect existing `reviewed_mcp_operations` (`expected_version`) so re-approving or adding tools does not fail with `409 Conflict`.

### Suggestions (Non-blocking)

- **`FXC-P02-G1-S1` (Inventory note on `trail grep "Phase 04"`):** `trail grep "Phase 04"` currently returns 12 hits: the 10 `expect(dead_code)` attributes listed in `TASK.md` plus 2 unrelated doc/module comments (`src/adapters/http/routes/ui_triggers/tests.rs:1`, `src/domain/workflow/causality.rs:276`). In AC3 / verification, verify zero `"Phase 04"` `expect(dead_code)` hits (e.g., `trail grep "Phase 04"` inspected or `trail grep "expect(.*Phase 04"`), or clarify the 2 unrelated historical comments so the final check is unambiguous.
- **`FXC-P02-G1-S2` (Card wait expiry UX):** When a recipient opens a connect/secret card link after the wait has already expired or been completed, `ui_vault_cards.rs` should still behave predictably (allow viewing/confirming without crashing, or show a clear non-resumed notice when `event_wait` returns `None`, while still enforcing `recipient_user_id == workspace.user.id` for any `workflow_integration_card_waits` row regardless of wait state).

---

## Round: `FXC-P02-G1` (Architecture Gate, decision revision `r2`) — 2026-12-13

- **Reviewer:** Reviewer B (`gemini-4-neon-high`, independent review)
- **Target:** `TASK.md` (`FXC-P02-G1`, decision revision `r2`)
- **Verdict:** **PASS** (with 4 concrete B1/B2 implementation guardrails below — verified during B1/B2 review)

### Disposition of `r1` Findings
- **`FXC-P02-G1-F1`:** Resolved at the architectural level (`RouteContract::Fallible` vs `wait_commit::expire` `workflow.wait_deadline` clarified, `registry/mod.rs::event_identity` located, `delivery_wakeups` hoisted in `src/infra/setup.rs` before `mail::workflow`, and `wait_account_hints::prepare_wake` explicitly covered — see guardrail `FXC-P02-G1-S3` below for the exact helper call inside `prepare_wake`).
- **`FXC-P02-G1-F2`:** Resolved (`workflow_integration_card_waits` pins `app_id`, `destination`, `proposal_id`, `secret_key`, `event_name` and enforces them + `recipient_user_id` + refusal of omitted/mismatched `correlation` across all `ui_vault_cards.rs` handlers; `participant_identities` joins on `(company_id, transport, namespace)` with `status = 'verified'` and exclusive DM `NOT EXISTS` check; `AddressTarget::Desk(binding.channel_id)` used for DM deliveries; `ensure_system_principal_on`, `content_exact = false`, `access_level = 0` specified; boundary-clean `IntegrationCardAppCatalog` port added; `proposal_id` checks `NOT consumed AND expires_at > clock_timestamp()`).
- **`FXC-P02-G1-F3`:** Resolved (`discover_raw_actions` supports raw `ExternalGatewayAction` + pure-BYOK override; `HttpConnections::list_http_operation_names` lists active `workflow_http_operations`; custody-owned `PostgresVault::revoke_host_binding_grants` inside `src/adapters/persistence/integrations/grants.rs` + `IntegrationBindings::revoke_company_binding_grants` enables cross-admin gateway disable without violating `scripts/integration-boundary.py`).
- **`FXC-P02-G1-F4`:** Resolved (`can_administer` vs `can_install_mcp` split in BOTH `GET /ui/integrations` and `GET /ui/integrations/catalog` with shared `McpInstallUiContext`; managed MCP connections and approve-tools form exposed to unit managers alongside `/ui/companies/{company}/mcp-connections/{id}`; `discovered_tools` validation and `updated.revision` + `reviewed_mcp_operations` `expected_version` / `policy_revision + 1` handled).
- **`FXC-P02-G1-S1` & `FXC-P02-G1-S2`:** Adopted cleanly.

### Implementation Guardrails for B1 & B2 (Non-blocking at Gate; Required in Code)
- **`FXC-P02-G1-S3` (B2 — Do NOT call `prepare_io` in `wait_account_hints::prepare_wake`):** `prepare_io` (`src/application/workflow/completion.rs:57-73`) rejects any step not in `is_io_kind(...)` with `AppError::Conflict("Workflow step is not an I/O completion")`, and `integration.request_connect` / `integration.request_secret` are NOT (and must not be) in `is_io_kind`. In `wait_account_hints::prepare_wake`, route `"integration.request_connect" | "integration.request_secret"` through a dedicated `waits::prepare_card_event(bundle, activation, event.payload)` helper that calls `validate_completion(bundle, activation, event.payload, RouteSelection::Success)` directly (after verifying the step type).
- **`FXC-P02-G1-S4` (B2 — Composite FK coherence on `workflow_integration_card_waits`):** Reference `workflow_waits(company_id, run_id, execution_id, id)` (`workflow_waits_company_id_run_id_execution_id_id_key`, `init_schema.sql:8135`) as a single 4-column composite FK `(company_id, run_id, execution_id, wait_id)` `ON DELETE CASCADE` (rather than separate FKs to `workflow_waits(company_id, id)` and `workflow_executions(company_id, id)`) so PostgreSQL enforces at the DB boundary that `wait_id`, `run_id`, and `execution_id` belong to the exact same wait row.
- **`FXC-P02-G1-S5` (B1 — Exact column & type names in SQL/Rust):**
  - The column on `workflow_http_operations` is `name` (not `operation_name` — see `src/adapters/persistence/workflow/http.rs:418,446`).
  - `host_scope` in `PostgresVault` (`src/adapters/persistence/integrations/grants.rs:50`) has type `HostBinding` (returned by `company_binding(company)`), not `HostScope`.
- **`FXC-P02-G1-S6` (B1 — Existing test caller of `disable_and_revoke_gateway`):** Update the existing test caller in `src/adapters/persistence/workflow/vault_tests/catalog_gateway_tests.rs:1049` when updating `disable_and_revoke_gateway`'s signature, and add a cross-admin (Admin B disables Admin A's gateway) assertion to AC2.

---

## Round: `FXC-P02-B1-R1` (Batch B1 Review) — 2026-12-13

- **Reviewer:** Reviewer B (`gemini-4-neon-high`, independent review)
- **Frozen snapshot digest:** `ea8cbf8dc40f27a456651964c1572e8a79ecd74fdd90fc83a1152e170c3f0c28` (verified via `snapshot.sh` + `check-evidence.py --expect-artifact`)
- **Independent checks run against `openbot_fxc_p02_review`:**
  - `cargo test --locked --offline --lib -- external_gateways_config_is_air_gapped_by_default_and_validates_inputs integration_composition_wires_mcp_installer_and_configured_gateways ui_integrations::tests catalog_gateway_tests`: **9 passed, 0 failed**
  - `python3 scripts/integration-boundary.py`: **PASS**
  - `cargo fmt --all -- --check && git diff HEAD --check`: **PASS**
  - `cargo test --locked --offline --test source_modules`: **8 passed, 0 failed**
  - `SQLX_OFFLINE=false DATABASE_URL=postgres://localhost/openbot_fxc_p02_review cargo sqlx prepare --check -- --all-targets`: **PASS**
  - `trail grep "Phase 04"`: **0 `expect(dead_code)` hits** (only the 2 unrelated historical doc comments remain)
- **Verdict:** **FAIL** (2 small blocking fixes required before accepting B1)

### Findings (Blocking)

1. **`FXC-P02-B1-F1` (Authorization error-swallowing violation of `src/AGENTS.md` in `ui_integrations.rs`):**
   - `src/adapters/http/routes/ui_integrations.rs:227-232` (`integrations_page`) and `src/adapters/http/routes/ui_integrations.rs:306-310` (`catalog_fragment`) both call `workspace.mcp_use_cases.unit_choices(workspace.user.id, company.id).await.unwrap_or_default()` to compute `can_install_mcp`.
   - `McpUseCases::unit_choices` returns `Err(AppError::NotFound(_))` for plain members, and `Err(AppError::Database(_))` / `Err(AppError::DatabaseTimeout(_))` / `Err(AppError::Internal(_))` on database errors. Using `.unwrap_or_default()` silently turns a DB outage into `can_install_mcp = false`, directly violating `src/AGENTS.md` (*"Don't collapse errors into defaults on authorization paths: any fallible call whose result feeds an authorization, authentication, or dedup decision propagates with `?`."*).
   - **Fix:** Extract a helper (e.g., `load_mcp_unit_choices(&workspace, company.id).await?`) that matches ONLY `Err(AppError::NotFound(_)) => Ok((Vec::new(), None))` and propagates every other error with `?`.

2. **`FXC-P02-B1-F2` (Partial state mutation before validation in `approve_mcp_tools` & directory lookup truncation past `MAX_CATALOG_LIMIT` in `install_mcp_directory_entry`):**
   - **Partial mutation in `approve_mcp_tools` (`src/adapters/http/routes/ui_integrations.rs:803-894`):** `approve_reviewed_tools` (lines 829-838) persists `enabled` and `tool_grants` on `company_mcp_connections` BEFORE `TypeName::parse` (line 850) and `McpOperation::review` (line 879) validate each selected tool's name and JSON schemas. If any selected tool fails `TypeName::parse` or `McpOperation::review`, the request returns `400 Bad Request` after already enabling the connection and saving `tool_grants` with incomplete `workflow_mcp_operations`.
     - **Fix:** Validate `TypeName::parse` and `McpOperation::review(cid, discovered, ActionEffect::Write, true, 1)` for every selected tool BEFORE calling `approve_reviewed_tools`.
   - **Silent 404 past entry #200 in `install_mcp_directory_entry` (`src/adapters/http/routes/ui_integrations.rs:747-760`):** `MAX_MCP_DIRECTORY_ENTRIES` is `512` (`src/application/integrations/catalog/mcp_directory.rs:22`), whereas `CatalogService::search` clamps `limit` to `MAX_CATALOG_LIMIT = 200` (`src/application/integrations/catalog/mod.rs:18,280`). Searching with `search: None, limit: Some(200)` silently drops entries 201..512, so a manager who finds an entry via `/ui/integrations?q=...` sees the Install button and gets `404 NotFound("MCP directory entry not found")` on submit.
     - **Fix:** Pass `search: Some(entry_id.to_owned())` alongside `source_kind: Some(CatalogSourceKind::McpDirectory)` and `limit: Some(200)` so the target entry matches before `.take(limit)`.

### Suggestions (Non-blocking)

- **`FXC-P02-B1-S1` (Custody query hardening in `grants.rs`):** In `PostgresVault::revoke_host_binding_grants` (`src/adapters/persistence/integrations/grants.rs:370-397`), also filter on `owner_namespace` (`client_namespace()`, matching `lifecycle.rs:88` and `status.rs:27`) and set `SET LOCAL lock_timeout = '5s'`.
- **`FXC-P02-B1-S2` (Gateway redirect anchor & duplicate action slug guard):**
  - `connect_external_gateway` (`ui_integrations.rs:956`) redirects to `#gateway-connection-{id}`, while `pages/integrations/connections.rs:265` only sets `data-gateway-connection="{id}"`. Add `id="gateway-connection-{id}"` on the `<article>` element.
  - In `import_gateway_actions` (`ui_integrations.rs:1037-1052`), deduplicate matched `discovered` actions by `action_slug` (e.g., via `BTreeMap`) so duplicate slugs across gateway apps do not trip `selections.len() != requested.len()`.
- **`FXC-P02-B1-S3` (File length):** `src/adapters/http/routes/ui_integrations.rs` is now `1,332` lines (above `src/AGENTS.md`'s ~1,000-line split threshold); consider splitting into `ui_integrations/{mod,mcp,gateways}.rs` if further route edits land there.

---

## Round: `FXC-P02-B1-R2` (Batch B1 Re-Review) — 2026-12-13

- **Reviewer:** Reviewer B (`gemini-4-neon-high`, independent review)
- **Live verified snapshot digest:** `abfd12f50c1664fb7c541985640175ece367b1317f0cdd1dd475584417c0fb14` (computed via `snapshot.sh plan/fix-connections/phases/p02/docs plan/fix-connections/COORDINATION.md`; note: Author A's `FXC-P02-B1-R2.evidence.json` recorded `556ab252a2c0b5a2acbc7d95f4a09584acb4279dda8d1af5a85f26fff3cf18a1` while all 5 R2 evidence log timestamps and all independent reviewer checks ran against the exact final tree `abfd12f50c1664fb7c541985640175ece367b1317f0cdd1dd475584417c0fb14` — update `HANDOFF.md` / `FXC-P02-B1-R2.evidence.json` digest to `abfd12f50c1664fb7c541985640175ece367b1317f0cdd1dd475584417c0fb14` as housekeeping)
- **Independent checks run against `openbot_fxc_p02_review`:**
  - `SQLX_OFFLINE=true DATABASE_URL=postgres://localhost/openbot_fxc_p02_review TEST_DATABASE_URL=postgres://localhost/openbot_fxc_p02_review cargo test --locked --offline --lib -- external_gateways_config_is_air_gapped_by_default_and_validates_inputs integration_composition_wires_mcp_installer_and_configured_gateways ui_integrations::tests catalog_gateway_tests`: **9 passed, 0 failed**
  - `python3 scripts/integration-boundary.py`: **PASS**
  - `cargo fmt --all -- --check && git diff HEAD --check`: **PASS**
- **Verdict:** **PASS**

### Disposition of `FXC-P02-B1-R1` Findings & Suggestions
- **`FXC-P02-B1-F1`:** **RESOLVED** — `load_mcp_unit_choices` (`src/adapters/http/routes/ui_integrations.rs:321-334`) maps ONLY `Err(AppError::NotFound(_)) => Ok((Vec::new(), None))` and propagates all other errors via `?`; used in both `integrations_page` (L228) and `catalog_fragment` (L303).
- **`FXC-P02-B1-F2`:** **RESOLVED** — `approve_mcp_tools` (`ui_integrations.rs:807-836`) pre-validates `actor`, `unit_id`, discovery membership, `McpToolName`, `TypeName::parse`, and `McpOperation::review(cid, discovered, ActionEffect::Write, true, 1)` for every selected tool BEFORE calling `approve_reviewed_tools` (verified by new regression assertion in `ui_integrations_tests.rs:997-1025`); `install_mcp_directory_entry` (`ui_integrations.rs:755-764`) uses `CatalogService::get(CatalogSourceKind::McpDirectory, entry_id)` (verified at `src/application/integrations/catalog/mod.rs:338-370` — full source scan, no `MAX_CATALOG_LIMIT` truncation).
- **`FXC-P02-B1-S1`:** **ADOPTED** — `PostgresVault::revoke_host_binding_grants` (`src/adapters/persistence/integrations/grants.rs:370-403`) filters on `owner_namespace` (`client_namespace()`) and sets `SET LOCAL lock_timeout='5s'`.
- **`FXC-P02-B1-S2`:** **ADOPTED** — `id="gateway-connection-{id}"` added in `pages/integrations/connections.rs:263`; duplicate `action_slug` deduplication added in `import_gateway_actions` (`ui_integrations.rs:1039-1052`).

Batch B1 is accepted; cleared to proceed to Batch B2 (`FXC-P02-B2`).

---

## Round: `FXC-P02-B2-R1` (Batch B2 Review) — 2026-12-14

- **Reviewer:** Reviewer B (`gemini-4-neon-high`, independent review)
- **Frozen snapshot digest:** `574e03f13fa5afc7d2b35177c928e81e5ad35537e7b14b0a2917a411d3bbe9d5` (exact match verified via `snapshot.sh plan/fix-connections/phases/p02/docs plan/fix-connections/COORDINATION.md` and `check-evidence.py --expect-artifact` → `PASS: 5`)
- **Review DB:** `openbot_fxc_p02_review` (dropped, recreated, and freshly migrated with updated `migrations/20260817000000_init_schema.sql` → `Applied 20260817000000/migrate init schema`)
- **Independent checks run against `openbot_fxc_p02_review`:**
  - `SQLX_OFFLINE=true DATABASE_URL=postgres://localhost/openbot_fxc_p02_review TEST_DATABASE_URL=postgres://localhost/openbot_fxc_p02_review cargo test --locked --offline --lib -- ui_vault_cards::tests workflow_registry memory_access_level_every_step_kind workflow_effect_free_kinds workflow_action_marker_owned_kinds bounded_root_budget_and_external_kinds integration_composition_wires_mcp_installer ui_integrations::tests external_gateways_config_is_air_gapped catalog_gateway_tests`: **48 passed, 0 failed** (including `ac5_integration_request_connect_e2e_in_app_slack_dm_recipient_only_tamper_refusal_and_single_resume`, `ac6_integration_request_secret_e2e_in_app_teams_dm_expiry_and_in_app_only`, `ac1`, `ac2`, `integration_composition_wires_mcp_installer_and_configured_gateways`, and all workflow registry/exactness/failure/sample tests)
  - `SQLX_OFFLINE=false DATABASE_URL=postgres://localhost/openbot_fxc_p02_review cargo sqlx prepare --check -- --all-targets`: **PASS**
  - `SQLX_OFFLINE=true cargo test --locked --offline --test source_modules`: **8 passed, 0 failed**
  - `python3 scripts/check-integration-docs.py`: **PASS**
  - `python3 scripts/integration-boundary.py`: **PASS**
  - `python3 scripts/workflow-sample-boundary.py`: **PASS**
  - `cargo fmt --all -- --check && git diff HEAD --check`: **PASS**
  - `trail grep "Phase 04"`: **0 `expect(dead_code)` hits** (only the 2 unrelated historical doc comments remain)
  - Unavailable in reviewer shell: `scripts/transport-boundary-check.sh` requires `rg` (not installed in reviewer shell; verified recorded as `transport boundary check passed` in `FXC-P02-B2-R1-boundaries.txt` and will also run in Author's final gate / CI).
- **Verdict:** **PASS**

### Verification Notes (Gate Guardrails & AC3 / AC5–AC8)
- **Schema & `.sqlx/` (`FXC-P02-G1-S4`):** Verified `public.messages.interactive_prompt` (`messages_interactive_prompt_check`) and `public.workflow_integration_card_waits` in `migrations/20260817000000_init_schema.sql`, including the 4-column composite FK `(company_id, run_id, execution_id, wait_id) REFERENCES public.workflow_waits(company_id, run_id, execution_id, id) ON DELETE CASCADE`, composite FK to `messages(company_id, id)`, FK to `users(id)`, `UNIQUE (company_id, run_id, correlation)`, and all pinned-column `CHECK` constraints. `cargo sqlx prepare --check -- --all-targets` passed cleanly against `openbot_fxc_p02_review`.
- **Workflow registry, compiler, exactness, failure, sample (`AC7`):** Verified `"integration.request_connect"` and `"integration.request_secret"` across `TYPES` (25 → 27), `registry/{mod,families,examples,metadata,help,tests,decision_tests}.rs`, `exactness_tests.rs`, `actions/failure.rs` (`marker_owned_effect_kind`), and `sample/{dispatch,tests}.rs`. Confirmed conflicting `wait.event` payload schemas for `integration.connected` / `integration.secret_saved` are rejected in both directions with `registry.event_schema`.
- **Atomic card parking, wakeups, and event resume (`FXC-P02-G1-S3`, `AC3`):**
  - Verified `wait_account_hints::prepare_wake` routes `"integration.request_connect" | "integration.request_secret"` to the dedicated `waits::prepare_card_event` (never `prepare_io`), and `WorkflowWorker::process_once` parks both steps via `park_integration_card` and signals hoisted `delivery_wakeups` (`src/infra/setup.rs`, threaded through `WorkflowEngineSetup` → `DecisionNotices::with_delivery_wakeups`).
  - Verified `IntegrationCardAppCatalog` boundary-clean wiring (`src/infra/integrations.rs` → `DecisionNotices::with_app_catalog`) and `park_integration_card_on` replay idempotency, recipient membership check, open/unconsumed `proposal_id` validation, canonical system message (`ensure_system_principal_on`, `role='system'`, `content_exact=false`, `access_level=0`), and exclusive verified Slack/Teams DM lookup (`messages.author_principal_id` is `NOT NULL`, `AddressTarget::Desk(binding.channel_id)`, `delivery_policy = 'in_app_only'` suppression).
- **Structured rendering & recipient-only enforcement (`AC5`, `AC6`, `FXC-P02-G1-S2`):**
  - Verified `ThreadMessageView.interactive_prompt` projection in `thread/views.rs`, clearance stripping in `thread/reads.rs::project_message`, and strict rendering from `message.interactive_prompt` in `pages/mailbox.rs::unrestricted_message_bubble` (never body text).
  - Verified `ui_vault_cards.rs::authorize_card_run_access` across `connect_consent_page`, `resume_connect_session`, `confirm_connect_and_resume`, `request_secret_page`, `submit_request_secret`, and `record_and_resume_event_wait`: enforces `recipient_user_id == workspace.user.id` (including against Company Owner both before and after completion/expiry), refuses omitted/mismatched `correlation` and tampered `app_id`/`destination`/`proposal_id`/`secret_key`/`event_name` (`403 Forbidden`), renders settled notices cleanly post-completion/post-expiry, resumes once with strictly non-secret event payload, and never reflects submitted secrets in HTML or run output.
  - Verified Teams Adaptive Card contains `Action.OpenUrl` with `APP_DOMAIN_NAME` prefix and zero `Input.Text`, and Slack Block Kit delivery uses `APP_DOMAIN_NAME` prefix on the exclusive DM binding only.
- **Docs (`AC8`):** Verified `docs/vault-integrations.md` accurately matches shipped MCP directory install/approve, external gateway env vars & startup rules, and card workflow steps, with stale `"Not yet available"` copy removed (`scripts/check-integration-docs.py` PASS).

### Suggestions (Non-blocking)
- **`FXC-P02-B2-S1` (Readability):** `park_integration_card_on` (`src/adapters/persistence/workflow/integration_cards.rs`) is ~350 lines; if touched again, extracting synchronous prompt/message-row construction into a pure sync helper would tighten readability without adding an async stack frame.
- **`FXC-P02-B2-S2` (Minor test polish):** Adding a short assertion in `ui_vault_cards_step_tests.rs` rendering a plain agent `ThreadMessageView` with `interactive_prompt: None` and card-like body text (asserting `!rendered.contains("data-prompt-kind=")`) would explicitly exercise the body-text non-rendering path alongside `mailbox.rs`.

Batch B2 is accepted; all `FXC-P02` batches (B1 + B2) have passed independent review. Cleared for final full-suite verification gate (`FXC-P02-FINAL`).





