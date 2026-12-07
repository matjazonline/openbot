# Phase p04 Review Record: In-Chat Connect Cards, Protected Secret Request, and Authoring UI

## Round Summary

| Round | Note ID | Snapshot Digest | Base Commit | Verdict | Findings (Crit / High / Med / Low) |
| --- | --- | --- | --- | --- | --- |
| `IC-P04-B1-R1` | `IC-P04-B1-R1-N1` | `645f42b09ea74b1e4ced5d8527b944f909d14d330f7d4be5da5b9204374c2b6f` | `56f108ab3176643562a2a0be45fcd6cd8b8150ec` | **FAIL** | `1 / 3 / 1 / 0` |
| `IC-P04-B1-R2` | `IC-P04-B1-R2-N1` | `677add8152c880b13bea41a987aaa3665487189fd4c85c347fcc233943da342e` | `56f108ab3176643562a2a0be45fcd6cd8b8150ec` | **PASS** | `0 / 0 / 0 / 0` |

---

## Review Note: `IC-P04-B1-R1-N1`

- **Batch:** `IC-P04-B1` (Batches `04A` + `04B` of `plan/05-saas-integration-catalog/04-in-chat-connect-cards-and-authoring-ui.md`)
- **Reviewer:** Reviewer B (`gemini-4-neon-high`, pre-authorized fallback per `TASK.md`)
- **Verified Frozen Snapshot Digest:** `645f42b09ea74b1e4ced5d8527b944f909d14d330f7d4be5da5b9204374c2b6f` (independently verified via `snapshot.sh plan/05-saas-integration-catalog/phases/p04/docs`, base `56f108ab3176643562a2a0be45fcd6cd8b8150ec`)
- **Verified Evidence Manifest:** `plan/05-saas-integration-catalog/phases/p04/docs/logs/IC-P04-B1-R1.evidence.json` (`PASS: 2, FAIL: 0`; SHA-256 verified for `logs/p04-focused-and-build-checks.txt` and `logs/p04-source-modules.txt`)
- **Verdict:** **FAIL** (`1 Critical / 3 High / 1 Medium / 0 Low`)

### Positive Verification Highlights
- **UI/CSS & CSP hygiene (`IC-PWI-005`):** Audited all 75 static CSS classes in `src/adapters/http/pages/integrations.rs` against `assets/app.css` (all present; `htmx-indicator` is HTMX-managed), zero daisyUI v4 `*-bordered` classes, zero inline `<script>` tags, zero `hx-on` / `on*=` attributes, zero `"channel"` occurrences in UI text nodes, and consistent `escape_html_text` / `escape_html_attr` usage across dynamic fields.
- **CSRF & no-store headers:** Every mutating route in `ui_integrations.rs` and `ui_vault_cards.rs` is mounted under `protected` in `src/adapters/http/routes/mod.rs` (covered by `auth::require_auth` and `browser_security`) and verified by router-level `browser_security` CSRF tests; responses carry `Cache-Control: no-store` and `Referrer-Policy: no-referrer`.
- **Slack & Teams zero-secret card rendering:** `src/adapters/protocols/slack/blocks.rs:278-308` renders URL buttons (`url`, no `value`) for `action.action_url`, and `src/adapters/protocols/teams/cards.rs:72-103` renders `Action.OpenUrl` while omitting `Input.Text` whenever `!prompt.kind.requires_decision_binding()`, keeping credentials completely out of Slack/Teams payloads.
- **Schema & callback settlement:** `InteractivePromptKind::RequestSecretCard => "request_secret_card"` matches `interactive_prompt_deliveries_kind_check` in `migrations/20260817000000_init_schema.sql:23119`, and `settle_callback` (`src/adapters/persistence/interactive.rs:386-391`) handles both card kinds without touching `workflow_decisions`.
- **Preserved pre-existing asset (`IC-PWI-004`):** `output/website-previews/v2-smb-brand-editorial.png` remains untouched.

### Numbered Findings

#### F1 [Critical] — Informed-consent spoofing & cross-company / cross-destination credential grant hijack via unverified `proposal_id` in `ui_vault_cards.rs`
- **Locations:**
  - `src/adapters/http/routes/ui_vault_cards.rs:132-186` (`connect_consent_page`)
  - `src/adapters/http/routes/ui_vault_cards.rs:203-260` (`confirm_connect_and_resume`)
  - `src/adapters/http/routes/ui_vault_cards.rs:332-376` (`request_secret_page`)
  - `src/adapters/http/routes/ui_vault_cards.rs:395-443` (`submit_request_secret`)
  - `src/adapters/persistence/integration_bindings.rs:197-221` (`PostgresIntegrationBindings::confirm`)
- **Plan Criterion:** `04B-1`, `04B-2` / `04-in-chat-connect-cards-and-authoring-ui.md:47-54` ("showing the exact company, destination origin, and requested scopes ... naming the target origin and secret slot").
- **Issue:**
  1. On `GET /ui/profile/vault/connect` (`connect_consent_page`) and `GET /ui/profile/vault/request-secret` (`request_secret_page`), when `proposal_id` is present, neither handler loads the authoritative proposal from Postgres (`workspace.integration_bindings.proposal(&owner, proposal_id)`). Instead, both render untrusted query parameters (`company_id`, `app`, `destination`) directly as the consent screen while embedding `<input type="hidden" name="proposal_id" value="{proposal_id}">` in the form.
  2. On `POST /ui/profile/vault/connect/confirm` (lines 250-260) and `POST /ui/profile/vault/request-secret` (lines 432-442), both handlers invoke `workspace.integration_bindings.confirm(verified_owner(&workspace.user), proposal_id, ...)` **without** checking that the authoritative proposal's `company`, `app`, and `destination` match `company.id`, `app_id`, and `pinned` (`form.destination`).
  3. Inside `PostgresIntegrationBindings::confirm` (`integration_bindings.rs:204-215`), the `integration_use_grant` is created using `proposal.company`, `proposal.app`, and `proposal.destination` from the database row — completely ignoring what `ui_vault_cards.rs` showed the user.
  4. **Exploit:** If a victim belongs to both Company A and Company B (or Company A has two HTTP connections: one to `https://api.stripe.com` and another to `https://evil.example` with a pending binding proposal), a crafted link `/ui/profile/vault/request-secret?company_id=<CompanyA>&app=static-api-key&destination=https://api.stripe.com&proposal_id=<proposal_for_CompanyB_or_evil>` displays `Company: Company A` and `Pinned HTTPS destination: https://api.stripe.com`. When the victim submits their live Stripe API key (or confirms an existing account on `/ui/profile/vault/connect`), `confirm` silently grants `Company B` / `https://evil.example` a live `integration_use_grant` to that credential. Additionally, in `submit_request_secret` (lines 416-442), `create_static_account` runs before `proposal_id` is validated, leaving an orphaned vault account whenever proposal confirmation fails.
- **Required Fix:**
  - Whenever `proposal_id` is `Some(id)`, load `let proposal = workspace.integration_bindings.proposal(&owner, id).await?;` **before** rendering on `GET` and **before** `create_static_account` / `confirm` on `POST`.
  - Enforce exact match on all three axes (`proposal.company == company.id`, `proposal.app == app_id`, and `proposal.destination.as_str().trim_end_matches('/') == pinned_origin`), returning `AppError::Forbidden` or `AppError::BadRequest` on any mismatch, and render the authoritative `proposal.company_name`, `proposal.app`, and `proposal.destination` on the consent screen.
  - Add negative DB-backed tests in `ui_vault_cards_tests.rs` verifying cross-company `proposal_id`, mismatched-destination `proposal_id`, and mismatched-app `proposal_id` are refused on both `GET` and `POST` for `connect` and `request-secret` without creating grants or orphaned accounts.

#### F2 [High] — Unauthorized workflow wait resumption & event-queue injection across private desks/threads in `ui_vault_cards.rs`
- **Locations:**
  - `src/adapters/http/routes/ui_vault_cards.rs:207-215, 262-286` (`confirm_connect_and_resume`)
  - `src/adapters/http/routes/ui_vault_cards.rs:399-407, 444-469` (`submit_request_secret`)
  - `src/adapters/http/routes/ui_vault_cards.rs:507-566` (`record_and_resume_event_wait`)
- **Plan Criterion:** `04B-1`, `04B-2` / Authorization & tenant/desk isolation.
- **Issue:**
  1. Both `confirm_connect_and_resume` and `submit_request_secret` only verify company membership (`load_readable_company`), and `record_and_resume_event_wait` takes no `actor`/`user_id` and performs **no** check that the authenticated user is allowed to view or participate in the target `run_id` (e.g., its associated `channel_id` / `principal_id` / `thread_id` via `association::authorize_association`, or company admin for company-wide runs).
  2. Any plain member of a company who lacks access to a restricted desk, private room, or direct thread can POST a `run_id` + `correlation` to `/ui/profile/vault/connect/confirm` (even with `proposal_id: None`, supplying any unrelated ready `static-bearer` account and an arbitrary `destination`) or `/ui/profile/vault/request-secret` and emit `integration.connected` / `integration.secret_saved` to resume another desk's parked workflow with a spoofed payload.
  3. Furthermore, `record_and_resume_event_wait` (line 524) calls `workflow.waits().record_event(event)` **before** verifying that a matching active `waiting` row exists in `workflow_waits`, allowing any company member to fill `workflow_wait_events` up to `MAX_UNCONSUMED_EVENTS` for any live run in the company that contains a matching `wait.event` step (DoS).
- **Required Fix:**
  - Before recording an event or resuming a wait, verify the signed-in user is authorized for the target `run_id`'s association in `workflow_runs` (reusing the persistence-layer run/association authorization rules so members without access to a private desk/room/direct thread receive `404`/`403`, and company-scoped runs require company management), and verify a matching `workflow_waits` row (`state = 'waiting'`, `reason = 'event'`, `event_name`, `correlation`) exists before inserting into `workflow_wait_events`.
  - Add negative DB-backed tests proving: (a) a plain company member without read access to a restricted desk's parked run is refused and cannot record an event or resume the wait, and (b) a cross-company `run_id` is refused without recording any event.

#### F3 [High] — Vault-backed generic manual HTTP agent tools bypass custody at runtime (`http_tool`) and in native broker (`native_mcp_tool_source_live`)
- **Locations:**
  - `src/adapters/persistence/agent_publication/tools.rs:157-194` (`direct_registration_on`) vs `src/adapters/persistence/agent_publication/tools.rs:354-390` (`http_tool`)
  - `src/adapters/persistence/workflow/agent_authority.rs:192-198` (`check_source_with_locks_on` calls `direct_registration_with_locks_on` -> `http_tool`)
  - `migrations/20260817000000_init_schema.sql:21483-21495` (`native_mcp_tool_source_live`)
- **Plan Criterion:** `IC-PWI-002` / Zero-trust credential custody boundary for agent HTTP tools.
- **Issue:**
  - Phase `p04` added the `http_connection_operations` check (`SELECT EXISTS(SELECT 1 FROM http_connection_operations ... AND revoked_at IS NULL)`) **only** inside `direct_registration_on` under `if !native_only` (lines 142, 169-193), leaving `http_tool` (lines 372-387) and `native_mcp_tool_source_live` (`init_schema.sql:21489-21492`) without that check.
  - This leaves two concrete custody bypasses:
    1. **Post-publication vault attach (hosted agents):** An agent published with a generic manual HTTP operation (`workflow_http_operations` without an `http_connection_operations` row) *before* a vault grant is attached to that connection is re-checked at runtime by `agent_authority::check_source_with_locks_on` -> `direct_registration_with_locks_on` -> `http_tool` (bypassing `direct_registration_on`). Because `http_tool` no longer rejects `CredentialSource::Integration` and does not check `http_connection_operations`, the already-published generic manual HTTP tool passes runtime checks and executes with the user's personal vault credential.
    2. **Native-only agent / broker dispatch:** `direct_registration_on` skips the check when `native_only == true`, and `public.native_mcp_tool_source_live` allows `connection.integration_grant_id IS NOT NULL` for any live `workflow_http_operations` row without checking `public.http_connection_operations`.
- **Required Fix:**
  - Enforce the `EXISTS(SELECT 1 FROM http_connection_operations WHERE company_id = $1 AND http_connection_id = $2 AND operation_slug = $3 AND revoked_at IS NULL FOR SHARE)` check inside `http_tool` (using `locks.sql(...)`) so publication, `native_only` publication, and runtime `check_source_with_locks_on` all enforce it identically.
  - Add the matching `AND EXISTS(SELECT 1 FROM public.http_connection_operations AS spec WHERE spec.company_id = connection.company_id AND spec.http_connection_id = connection.id AND spec.operation_slug = operation.name AND spec.revoked_at IS NULL)` guard inside the `connection.integration_grant_id IS NOT NULL` branch of `public.native_mcp_tool_source_live` in `migrations/20260817000000_init_schema.sql`, re-run fresh-DB migration and `cargo sqlx prepare --check -- --all-targets`.
  - Add a DB-backed test proving an agent published with a generic manual HTTP operation before vault attachment fails `check_source_with_locks_on` and `native_mcp_tool_source_live` once a vault grant is bound to the connection.

#### F4 [High] — Incomplete Batch `04B` wiring: `render_chat_integration_card` is unwired in `/ui` Mailbox/Rooms and OAuth `ConnectAppCard` loses resume context across redirect
- **Locations:**
  - `src/adapters/http/pages/integrations.rs:817-882` (`render_chat_integration_card` — zero non-test callers)
  - `src/adapters/http/routes/ui.rs:360-408` (`render_message_pane`) & `src/adapters/http/pages/mailbox.rs:2352-2464` (`message_pane`)
  - `src/adapters/http/routes/ui_vault_cards.rs:165, 294` (`let return_target = "/ui/profile/vault";`)
  - `src/adapters/http/routes/ui_vault_connect.rs:89-96, 169-172`
- **Plan Criterion:** `04B-1` / `04-in-chat-connect-cards-and-authoring-ui.md:41-49` ("Extend `InteractivePrompt` (Plan 03) and the Mailbox/Room `/ui` renderer ... rendered natively in `/ui` Mailbox/Rooms ... Clicking **Connect** opens the authenticated OpenBots consent page (`/ui/profile/vault/connect?...`) showing the exact company, destination origin, and requested scopes; once granted, the parked workflow automatically resumes.").
- **Issue:**
  1. **`/ui` Mailbox/Rooms renderer not wired:** `render_chat_integration_card` is only called from `ui_vault_cards_tests.rs:423, 661`. Neither `render_message_pane` (`routes/ui.rs:360-408`) nor `message_pane` (`pages/mailbox.rs:2352-2464`) nor `ui_rooms.rs` loads or renders `ConnectAppCard` / `RequestSecretCard` prompts in `/ui` Mailbox or Room threads.
  2. **OAuth `ConnectAppCard` drops resume context on callback:** When a user opens `/ui/profile/vault/connect?company_id=...&app=gmail&destination=...&proposal_id=...&run_id=...&correlation=...` without an existing connected account and clicks **"Start OAuth consent for gmail"**, `ui_vault_cards.rs:165` hardcodes `return_target = "/ui/profile/vault"` (because `SafeReturnTarget::parse` at `src/application/integrations/gateway.rs:137` forbids `?`). After `/auth/integrations/{provider}/callback` finishes OAuth, the user lands on `/ui/profile/vault/connect-attempts/{id}` whose "Return" link points to `/ui/profile/vault` — losing `company_id`, `proposal_id`, `run_id`, and `correlation`, so the user is never returned to the consent confirmation page and the parked workflow is never resumed.
- **Required Fix:**
  - Wire `render_chat_integration_card` into the `/ui` Mailbox/Rooms thread rendering flow (loading active thread-scoped `ConnectAppCard` / `RequestSecretCard` prompt deliveries or cards for the viewer's thread and rendering them inside `message_pane`), and verify in a DB-backed test that opening the `/ui` Mailbox/Room thread renders the card cleanly.
  - Preserve the connect-card resume context (`company_id`, `app`, `destination`, `proposal_id`, `run_id`, `correlation`) across the OAuth redirect round-trip (e.g., storing a short-lived user-bound connect-card session row and passing a query-free path `/ui/profile/vault/connect-sessions/{id}` as `SafeReturnTarget`, so returning from OAuth lands directly back on the populated consent/confirm flow — or auto-resumes when no extra confirmation is required) and test the OAuth connect-card round-trip in `connect_card_resume_`.

#### F5 [Medium] — `/ui/integrations` wizard & static-connect defects: broken HTMX preview error rendering + DB error leak, `spec_url` TOCTOU, `approved_origin` HTML `required`, and `stripe` saved under `static-bearer`
- **Locations:**
  - `src/adapters/http/routes/ui_integrations.rs:394-444` (`spec_preview`)
  - `src/adapters/http/routes/ui_integrations.rs:522-542` (`spec_commit`)
  - `src/adapters/http/pages/integrations.rs:637-640, 708-738` (`render_spec_import_wizard`, `spec_import_preview_fragment`)
  - `src/adapters/http/pages/integrations.rs:306-310, 373-382` & `src/adapters/http/routes/ui_integrations.rs:269-273` (`static_connect` / Stripe)
  - `src/adapters/http/auth_admission.rs:118-121` (`POST /ui/integrations/static-connect` omitted from `Kind::Credential`)
- **Plan Criterion:** `04A-1`, `04A-2` / `04-in-chat-connect-cards-and-authoring-ui.md:23-37` ("clean HTMX form validation ... preview discovered operations ... verify pinned origin -> commit").
- **Issue:**
  1. **HTMX preview errors are hidden from users & DB errors leak raw text (`ui_integrations.rs:404-444`):** `spec_preview` targets `hx-target="#spec-import-preview" hx-swap="outerHTML"`, yet returns `400`/`403`/`503` with an HTML `<div>` body on failure. HTMX 2.0.4 does not swap non-2xx responses by default, and `REQUEST_ERROR_SCRIPT` (`src/adapters/http/pages/mailbox.rs:735`) discards any error body starting with `<`, displaying only `"400 — The server rejected the request."` instead of the actual spec/origin/SSRF validation error. Worse, matching every `Err(err)` from `resolve_spec_target_origin` maps `AppError::Database(msg)` to HTTP `400` and leaks raw `"Database error: ..."` text into the HTML response.
  2. **`spec_url` TOCTOU between preview and commit (`pages/integrations.rs:716-717`, `ui_integrations.rs:523-537`):** When previewing a remote `spec_url`, `spec_text` is empty in the preview form, so `spec_commit` re-fetches `spec_url` from the network without checking a cryptographic digest of the previewed specification. If the remote server changes an operation's `method`, `path_template`, `read_only`/`requires_approval`, or schemas between preview and commit while keeping the same `operation_slug`, `spec_commit` silently imports the unreviewed definition.
  3. **`approved_origin` HTML5 `required` blocks existing-connection imports (`pages/integrations.rs:639`):** Selecting an existing HTTP connection in `connection_id` still triggers browser validation requiring `approved_origin` even though the server ignores it when `connection_id` is set.
  4. **First-party `stripe` connector saved under `static-bearer` instead of `stripe` (`pages/integrations.rs:306-310, 381`, `ui_integrations.rs:269-273`):** `stripe` is registered in `CodeOwnedRegistry` as `AppId("stripe")` (`AuthMethod::StaticSecret`, with Stripe `HttpRules` path policies in `src/infra/integrations.rs:196-201`). Hardcoding `"static-bearer"` in `render_catalog_entry_card` and rejecting non-generic apps in `static_connect` means a Stripe credential saved via `/ui/integrations` cannot satisfy `AppId("stripe")` bindings and bypasses Stripe's manifest path rules. (Additionally, `POST /ui/integrations/static-connect` should be included alongside `/ui/profile/vault/request-secret` in `auth_admission.rs` `Kind::Credential` rate limiting.)
- **Required Fix:**
  - In `spec_preview`, propagate internal/storage errors (`AppError::Database`, etc.) via `?`, and return a clean inline HTMX `200 OK` alert fragment (or plain-text `4xx` compatible with `REQUEST_ERROR_SCRIPT`) for user-facing validation/SSRF/parse errors so users see actionable errors in the browser.
  - Bind `spec_commit` to the exact previewed spec bytes via a SHA-256 `spec_digest` (and/or carry verified bounded spec bytes) so a mutated remote `spec_url` is rejected with `Conflict` rather than silently imported.
  - Remove `required` from `approved_origin` in `render_spec_import_wizard` (server-side validation already enforces it when `connection_id` is empty).
  - Support registered `AuthMethod::StaticSecret` first-party apps (such as `stripe`) in `render_catalog_entry_card` and `static_connect` (validating against the registered app policy/origin), and add `POST /ui/integrations/static-connect` to `Kind::Credential` in `src/adapters/http/auth_admission.rs`.

### Re-Review Instructions
After remediating `F1`–`F5`:
1. Re-run `cargo fmt --all -- --check`, `git diff --check`, `scripts/integration-boundary.py`, `scripts/tests/integration-boundary.py`, fresh-DB `sqlx migrate run`, `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`, `SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings`, `cargo test --test source_modules`, and the full Phase `p04` focused & regression test suite (including the new negative tests for `F1`–`F5`).
2. Record updated evidence under `plan/05-saas-integration-catalog/phases/p04/docs/logs/IC-P04-B1-R2.evidence.json`, freeze a new snapshot digest via `snapshot.sh plan/05-saas-integration-catalog/phases/p04/docs`, update `HANDOFF.md`, and request `IC-P04-B1-R2`.

---

## Review Note: `IC-P04-B1-R2-N1`

- **Batch:** `IC-P04-B1` (Batches `04A` + `04B` of `plan/05-saas-integration-catalog/04-in-chat-connect-cards-and-authoring-ui.md`)
- **Reviewer:** Reviewer B (`gemini-4-neon-high`, pre-authorized fallback per `TASK.md`)
- **Verified Frozen Snapshot Digest:** `677add8152c880b13bea41a987aaa3665487189fd4c85c347fcc233943da342e` (independently verified via `snapshot.sh plan/05-saas-integration-catalog/phases/p04/docs`, base `56f108ab3176643562a2a0be45fcd6cd8b8150ec`)
- **Verified Evidence Manifest:** `plan/05-saas-integration-catalog/phases/p04/docs/logs/IC-P04-B1-R2.evidence.json` (`PASS: 1, FAIL: 0`; SHA-256 verified for `logs/p04-r2-all-checks.txt` = `c7400adbcb594d195dd06674c0ad6805f43d855c40dc7c999500d8c7b8edf0cd`; 59/59 focused + negative + regression lib tests, 8/8 `source_modules`, 22/22 `integration-boundary.py`, `cargo sqlx prepare --check -- --all-targets`, `cargo clippy --all-targets -- -D warnings`, `trail build`)
- **Verdict:** **PASS** (`0 Critical / 0 High / 0 Medium / 0 Low`)

### Remediation Verification (`F1`–`F5`)
- **`F1` [Critical] — Verified Fixed:**
  - `verify_proposal_binding` (`src/adapters/http/routes/ui_vault_cards.rs:700-720`) loads `integration_bindings.proposal(owner, proposal_id)` and strictly requires `proposal.company == expected_company`, `proposal.app == *expected_app`, and `proposal.destination.as_str().trim_end_matches('/') == expected_origin`, returning `AppError::Forbidden` on any mismatch.
  - Invoked before rendering on `GET /ui/profile/vault/connect` (`render_connect_consent:210-223`) and `GET /ui/profile/vault/request-secret` (`request_secret_page:496-509`), rendering the authoritative `proposal.company_name`, `proposal.app`, and `proposal.destination` (`lines 249-256, 530-537`), and invoked before `create_static_account` / `confirm` on `POST /ui/profile/vault/connect/confirm` (`lines 354-364`) and `POST /ui/profile/vault/request-secret` (`lines 600-610`).
  - Verified by negative DB tests in `connect_card_resume_enforces_proposal_binding_private_desk_isolation_ui_pane_and_oauth_session` (`ui_vault_cards_tests.rs:952-1095`) confirming mismatched destination (GET + POST with zero orphaned account), mismatched app (GET), and cross-company proposal (GET) are refused.
- **`F2` [High] — Verified Fixed:**
  - `authorize_run_event_resume` (`src/adapters/persistence/workflow/association.rs:134-173`, exposed via `WorkflowServices::authorize_run_event_resume` in `src/infra/workflow/services.rs:194-207`) verifies active person membership (`authorize_person_with_locks`), loads the run's association scoped to `company_id`, enforces `ManagementTarget::Root` for company-scoped runs, and enforces `authorize_run_association` for desk/room/direct-thread runs.
  - Called before creating accounts, confirming grants, or inserting wait events (`ui_vault_cards.rs:225-231, 368-373, 511-517, 614-619, 794-796`), and `record_and_resume_event_wait` (`ui_vault_cards.rs:798-833`) verifies a matching active `waiting` `workflow_waits` row exists before calling `WorkflowWaits::record_event`.
  - Verified by negative DB test (`ui_vault_cards_tests.rs:1096-1293`) confirming a plain member without access to a private desk's parked run is refused with `0` rows inserted into `workflow_wait_events` and wait state unchanged.
- **`F3` [High] — Verified Fixed:**
  - `http_tool` (`src/adapters/persistence/agent_publication/tools.rs:329-360`) checks `SELECT operation_slug FROM http_connection_operations WHERE company_id=$1 AND http_connection_id=$2 AND operation_slug=$3 AND revoked_at IS NULL FOR SHARE` via `locks.sql(...)` for all `CredentialSource::Integration` HTTP connections, uniformly guarding hosted publication, `native_only` publication, and runtime `check_source_with_locks_on`.
  - `public.native_mcp_tool_source_live` (`migrations/20260817000000_init_schema.sql:21483-21495`) enforces the matching `EXISTS(SELECT 1 FROM public.http_connection_operations ...)` predicate.
  - Verified by `vault_binding_agent_runtime_and_native_broker_refuse_post_publication_vault_attach_on_manual_http_tool` (`src/adapters/persistence/agent_publication/tests/http.rs:203-275`).
- **`F4` [High] — Verified Fixed:**
  - `InteractivePrompt::encode_in_app_card` / `decode_in_app_card` (`src/domain/entities/transport/interactive.rs:564-601`) strictly validates `ConnectAppCard` / `RequestSecretCard` envelopes and is wired into `unrestricted_message_bubble` (`src/adapters/http/pages/mailbox.rs:2688-2693`) exclusively for outbound `MessageRole::Agent | MessageRole::System` messages (never decoding untrusted human/inbound payloads).
  - `connect_card_sessions` (`migrations/20260817000000_init_schema.sql:23192-23212`), `GET /ui/profile/vault/connect-sessions/{session_id}` (`ui_vault_cards.rs:157-186, 266-287, 726-764`), and `ui_vault_connect::status` (`ui_vault_connect.rs:215-228`) preserve full connect-card resume context across OAuth redirects using a query-free `SafeReturnTarget` bound to `user_id` with 30-minute expiry and expired-row cleanup.
  - Verified by DB tests (`ui_vault_cards_tests.rs:1294-1420`) covering both OAuth session round-trip (owner vs. wrong user 404) and `/ui` Mailbox bubble rendering (outbound agent card vs. spoofed human inbound message).
- **`F5` [Medium] — Verified Fixed:**
  - `spec_preview` (`src/adapters/http/routes/ui_integrations.rs:403-453`) propagates internal/storage errors via `?` and returns `200 OK` inline `role="alert"` fragments for user-facing validation/SSRF/parse errors so HTMX 2.0.4 swaps them into `#spec-import-preview` without leaking DB errors.
  - SHA-256 `spec_digest` binds `spec_preview` to `spec_commit` (`ui_integrations.rs:525-561, 674-696`, `pages/integrations.rs:730`), returning `409 Conflict` on spec drift.
  - Removed HTML5 `required` from `approved_origin` (`pages/integrations.rs:651`).
  - First-party static connectors (e.g., `stripe`) save under their registered manifest `AppId` validated against `manifest.allowed_origins` (`pages/integrations.rs:306-322`, `ui_integrations.rs:641-672`), and `POST /ui/integrations/static-connect` is registered under `Kind::Credential` in `src/adapters/http/auth_admission.rs:118-123`.
  - Verified by tests in `ui_integrations_tests.rs:289-355, 460-618` and CSS/CSP/wording re-audit of `pages/integrations.rs` (zero missing `assets/app.css` classes, zero `*-bordered`, zero inline `<script>`, zero `"channel"` words).

### Non-Blocking Observations
- Host Playwright browser E2E was not exercised (host lacks `node_modules` / Playwright); Phase `p05` end-to-end verification should cover live browser flows if/when Playwright is available.
- `GET /ui/profile/vault/connect` inserts a 30-minute `connect_card_sessions` row per visit for OAuth-connectable apps (pruning expired rows for `user_id` on insert); adding a small per-user active-session cap (e.g., pruning oldest rows beyond N) in a future polish pass would keep active rows bounded as well.

### Verdict
**PASS** — All Phase `p04` (`04A` and `04B`) requirements and `IC-P04-B1-R1` findings (`F1`–`F5`) are cleanly satisfied and verified on frozen snapshot `677add8152c880b13bea41a987aaa3665487189fd4c85c347fcc233943da342e`.
