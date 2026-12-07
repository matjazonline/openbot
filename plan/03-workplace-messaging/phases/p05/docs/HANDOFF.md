# Phase p05 Handoff: Integration, Verification, and Operations

- **Status:** Accepted in phase (`WM-P05-B1-R2-N1` PASS — verified snapshot `1e4f21485fd9e98b31cb227243bf940c8e1b2e659a7adac7b906f651351298ca`)
- **Coordination:** Revision 5 (`plan/03-workplace-messaging/phases/p05/docs/logs/coordination-rev5.md`)
- **Active batch:** `WM-P05-B1` (Batches 05A + 05B — R2 remediation of `WM-P05-B1-R1-N1` findings `F1`–`F4` and suggestions `S1`–`S3`)
- **Frozen review snapshot:** `1e4f21485fd9e98b31cb227243bf940c8e1b2e659a7adac7b906f651351298ca` (computed via `snapshot.sh plan/03-workplace-messaging/phases/p05/docs`)
- **Evidence bundle:** `plan/03-workplace-messaging/phases/p05/docs/logs/WM-P05-B1-R2.evidence.json`
- **Reviewer model selection:** `agy usage --json` checked at `p05` boundary (`Claude and GPT models` `3p-weekly` = `0%`, resets `2026-12-12T12:10:26Z`; `Gemini Models` `gemini-weekly` = `52%`, `gemini-5h` = `89%`) -> pre-authorized fallback `gemini-4-neon-high` (`Model: "inherit"`).

## R2 Remediation Summary (`WM-P05-B1-R1-N1` -> `WM-P05-B1-R2`)
- **F1 [High] — Gate admin diagnostics, installations, and desk bindings strictly on `can_manage`:**
  - In `src/adapters/http/routes/ui_messaging.rs` and `src/adapters/http/pages/messaging_integrations.rs`, gated `Health & Rate-Limit Diagnostics`, `/ui/deliveries` links, `Connected Provider Installations`, and `Desk Bindings` on `can_manage`.
  - When `!can_manage`, skipped `list_bindings_for_company` and `load_diagnostics`, passed empty bindings/diagnostics, and filtered installations down to `InstallationStatus::Active` only (so active members can link their own Slack/Teams/WhatsApp identities without reading admin telemetry, bindings, error details, or disconnected installation metadata).
- **F2 [Medium] — UI-native Slack/Teams install-start POST handlers (`303 See Other` / styled `400` UI alert):**
  - Added `POST /ui/integrations/messaging/slack/install` and `POST /ui/integrations/messaging/teams/install` in `src/adapters/http/routes/ui_messaging.rs` returning `Redirect::to(&url)` (`303 See Other`) when configured or rendering a styled `400 Bad Request` workspace alert when unconfigured, and replaced the `<a href="/api/...">` install anchors in `messaging_integrations.rs` with `<form method="post">`.
  - Centralized all 6 write routes in `WRITE_ROUTES` (tested end-to-end behind `browser_security`).
- **F3 [Medium] — Preserve regional Teams `service_url` when blank:**
  - Passed `service_url: Option<String>` (`None` when blank) into `TeamsBindingRequest` in `src/adapters/http/routes/ui_messaging.rs` so regional `installation.metadata["service_url"]` (e.g., EMEA/AMER/APAC) is preserved rather than overwritten with the global default.
- **F4 [Medium] — Real `browser_security` CSRF test + DB-backed F1/F2/F3/S1/S2 coverage:**
  - Rewrote `src/adapters/http/routes/ui_messaging_tests.rs` to add `ui_messaging_every_write_route_refuses_cross_origin_cookie_post` (exercising all 6 `WRITE_ROUTES` behind `browser_security` for cross-origin refusal and same-origin acceptance) and expanded `ui_messaging_enforces_tenancy_consent_xss_escaping_and_member_identity_linking` to assert non-manager redaction of diagnostics/bindings/disconnected installations, private-desk & room refusal in `bind_desk`, regional Teams `service_url` preservation when blank, and `303 See Other` vs styled `400` UI alert on Slack/Teams install-start.
- **S1 / S2 / S3:**
  - `S1`: Used `channel.kind == ChannelKind::Desk && channel.access_mode == ChannelAccessMode::Public` and `ws.slack_config.oauth_configured()` in `ui_messaging.rs`.
  - `S2`: Gated the desk-binding form in `messaging_integrations.rs` on `channels.iter().any(|c| !c.is_room())`.
  - `S3`: Added `CommitPlan::content()` in `src/application/use_cases/thread/ingest/commit.rs` and passed canonical `plan.content()` into `plan_binding_mirrors` in `src/application/use_cases/thread/ingest/mod.rs`.

## R1 Summary of Changes (retained)
- **Atomic multi-transport mirroring (`05A-1`):** `ThreadUseCases::plan_binding_mirrors`, `CommitPlan::{content, set_deliveries}`, `create_deliveries` binding `stored.id` inside the same transaction, exact `binding_id` selection in `DeliveryComposer::interface`.
- **Cross-transport E2E, adversarial, concurrency, and zero-egress test suites (`05A-1`..`05A-5`):** `src/adapters/persistence/transport/{mod.rs,cross_transport_tests.rs}` + `src/adapters/http/routes/webhooks/cross_transport_webhook_tests.rs` + `src/adapters/persistence/thread/test_support.rs`.
- **Unified `/ui/integrations/messaging` workspace (`05B-1`):** `src/adapters/http/pages/messaging_integrations.rs`, `src/adapters/http/routes/ui_messaging.rs`, `src/adapters/http/routes/ui_messaging_tests.rs` (all 77 utility classes verified present in `assets/app.css`).
- **Operator docs (`05B-2`):** `docs/transport_architecture.md`, `docs/deploy.md`, `README.md`.

## Verification Summary (`R2`)
- Build, lint, docs, boundary, and SQLx offline checks (`logs/p05-r2-build-checks.txt`): `cargo fmt --all -- --check`, `git diff --check`, `scripts/check-integration-docs.py`, `scripts/integration-boundary.py`, `scripts/workflow-sample-boundary.py`, `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`, `SQLX_OFFLINE=true cargo check --locked --offline --all-targets`, and `SQLX_OFFLINE=true cargo clippy --locked --offline --all-targets -- -D warnings`: **PASS**.
- CSS class audit on `src/adapters/http/pages/messaging_integrations.rs`: **77/77 classes present in `assets/app.css`** (0 missing).
- Focused + adapter regression tests (`logs/p05-r2-focused-tests.txt`): `source_modules` (8/8), `ui_messaging_` + `cross_transport_` + `dependency_tests` + `desk_wording` + `rendered_markup_carries_no_inline_javascript` (23/23), and `chat_kit` + `slack_adapter_tests` + `teams_adapter_tests` + `whatsapp_adapter_tests` + `daisyui` (26/26): **PASS** (57/57).
- Stack-budget gate (`logs/p05-r2-stack-budget.txt`): `scripts/stack-budget.sh --offline -- ui_messaging_ cross_transport_ slack_adapter_tests teams_adapter_tests whatsapp_adapter_tests` at stock 2048 KiB `RUST_MIN_STACK`: **PASS** (22/22).
- `trail build`: graph rebuilt cleanly.
- Full `--all-targets` baseline (`logs/p05-full-suite.txt`) and `scripts/transport-boundary-check.sh` / Node / Playwright / Docker gates: honestly recorded as **NOT EXERCISED** in `WM-P05-B1-R2.evidence.json` due to uninstalled host `rg`, `node_modules` (`tailwindcss`, `zod`, Playwright), and Docker.
