# Phase p04 — In-Chat Connect Cards, Protected Secret Request, and Authoring UI

- **Plan phase:** `plan/05-saas-integration-catalog/04-in-chat-connect-cards-and-authoring-ui.md`
- **Coordination revision acknowledged:** Revision 4 (`logs/coordination-rev4.md`), active decisions `IC-PWI-001`–`IC-PWI-005`, contracts `05IC-C001 / r1`, `05IC-C002 / r1`, `05IC-C003 / r1`.
- **Reviewer selection (`agy usage --json` at p04 boundary):** `Claude and GPT models` `3p-weekly = 0%` (resets `2026-12-12T12:10:26Z`), `Gemini Models` `gemini-weekly = 36%`, `gemini-5h = 51%` -> pre-authorized fallback `gemini-4-neon-high` (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`).

## Scope & Batches

### Batch `04A` — Searchable `/ui/integrations` catalog, connection governance, and OpenAPI/GraphQL import wizard
- Wire `CatalogService` (first-party manifests + optional configured `McpDirectorySource`) and `GuardedSpecFetcher` into `IntegrationServices` / `AppState`, and expose `WorkflowServices::http_connection_operations()` and `WorkflowServices::waits()`.
- Add server-rendered HTMX UI module `src/adapters/http/pages/integrations.rs` and protected routes `src/adapters/http/routes/ui_integrations.rs` (mounted in `src/adapters/http/routes/mod.rs` under `auth::require_auth` and `ui_error_feedback`):
  - `GET /ui/integrations` and `GET /ui/integrations/catalog` (HTMX partial search `?q=...` and category filter `?category=...`).
  - One-click **Connect** launching manifest OAuth flows (`/ui/profile/vault/apps/{app}/connect`) or rendering inline static API key / Bearer token forms (`POST /ui/integrations/static-connect`) displaying the exact pinned HTTPS origin before saving, with zero secret reflection in rendered HTML.
  - Strictly user-scoped personal vault accounts section (plain members cannot view another user's private vault accounts or mutate company connections).
  - Manager-only company HTTP & MCP connections section displaying imported OpenAPI/GraphQL operations, scope bundles, and per-operation **Auto-allow vs. Require approval** toggle (`POST /ui/integrations/http-connections/{connection_id}/operations/{operation_slug}/approval`).
  - Manager-only OpenAPI / GraphQL import preview wizard (`POST /ui/integrations/spec/preview`, `POST /ui/integrations/spec/commit`) supporting pasted spec or SSRF-safe HTTPS URL fetch via `GuardedSpecFetcher`, Read vs. Mutating grouping, checkbox selection, pinned origin verification, and `HttpConnectionOperations::import_spec_operations` persistence.
  - Full CSRF coverage (`WRITE_ROUTES` behind `browser_security`), XSS escaping, zero inline `<script>`, zero `*-bordered` daisyUI v4 classes, "desk" wording compliance, and CSS classes verified against `assets/app.css`.

### Batch `04B` — In-chat `ConnectAppCard` and protected secret-request flow (`request_secret`)
- Extend `InteractivePromptKind` (`src/domain/entities/transport/interactive.rs`) with `RequestSecretCard => "request_secret_card"` and update `interactive_prompt_deliveries_kind_check` in `migrations/20260817000000_init_schema.sql` plus `src/adapters/persistence/interactive.rs`.
- Add bounded, validated `action_url: Option<String>` on `InteractiveAction` (allowing only safe OpenBots HTTPS/relative `/ui/profile/vault/...` targets) and typed builders `InteractivePrompt::connect_app_card(...)` / `InteractivePrompt::request_secret_card(...)`.
- Render `ConnectAppCard` and `RequestSecretCard`:
  - In `/ui` Mailbox/Rooms as server-rendered HTMX card fragments (`pages::render_chat_integration_card`) with zero inline `<script>`.
  - In Slack Block Kit (`src/adapters/protocols/slack/blocks.rs`) as clean URL buttons opening OpenBots' authenticated HTTPS page (never collecting secrets in Slack).
  - In Microsoft Teams Adaptive Cards v1.5 (`src/adapters/protocols/teams/cards.rs`) as `Action.OpenUrl` cards omitting `Input.Text` (never collecting secrets in Teams).
- Add authenticated HTTPS consent & secret submission routes on `ui_vault_connect`:
  - `GET /ui/profile/vault/connect` and `POST /ui/profile/vault/connect/confirm`: renders exact company, app, pinned origin, scopes, starts OAuth with validated `SafeReturnTarget`, confirms company binding proposal when supplied, and resumes any parked workflow wait (`WorkflowWaits::record_event` + `resume_wait` + `wake_workers`) cleanly with strictly non-secret event payload.
  - `GET /ui/profile/vault/request-secret` and `POST /ui/profile/vault/request-secret`: renders protected secret form with exact company and pinned HTTPS destination, writes directly to encrypted personal vault via `IntegrationGateway::create_static_account`, confirms binding proposal if supplied, resumes parked workflow wait cleanly with strictly non-secret payload, returns cleared HTML with `Cache-Control: no-store` and `Referrer-Policy: no-referrer`, and guarantees zero secret leakage into HTML, `messages`, `workflow_steps`, `workflow_executions`, `workflow_events`, `workflow_run_events`, or `organization_audit_events`.

## Verification Plan
- Focused DB-backed and route/page tests:
  - `ui_integrations_catalog_` (search/category HTMX, RBAC member vs manager, cross-company isolation, static connect pinned origin & zero secret reflection, OpenAPI/GraphQL preview + commit, approval switch, CSRF `browser_security`, XSS escaping).
  - `connect_card_resume_` & `protected_secret_card_` (card rendering in `/ui` + Slack + Teams, authenticated OAuth/secret grant + binding confirmation, parked workflow wait resume, zero secret string in HTML, `messages`, `workflow_steps`, `workflow_executions`, `workflow_events`, `workflow_run_events`, `organization_audit_events`).
- Regression & boundary checks:
  - `desk_wording`, `rendered_markup_carries_no_inline_javascript`, `every_stored_enum_matches_its_database_constraint`, `slack_blocks`, `teams_adaptive_card`, `integration_connect_`, `vault_binding_`.
  - Fresh disposable PostgreSQL DB migration (`sqlx migrate run`), `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`, `SQLX_OFFLINE=true cargo check --all-targets`, `SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings`, `cargo test --test source_modules`, `python3 scripts/integration-boundary.py`, `python3 scripts/tests/integration-boundary.py`.
