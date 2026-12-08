# Phase 05 Task Record: Integration, Verification, and Operations (`p05`)

## Identity & Settings
- **Plan:** `plan/07-external-event-triggers`
- **Phase ID:** `p05`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p05/docs/`
- **Coordination authority:** `/Users/mac02/dev/openbot/plan/07-external-event-triggers/COORDINATION.md` (last checked rev `5`; applicable notices: `ET-PWI-001/r1`..`ET-PWI-006/r1`, `07ET-C001/r1`, `07ET-C002/r1`, `07ET-C003/r1`, `07ET-C004/r1` — acknowledged)
- **Root / Author (A):** conversation `1561246a-e8e0-4d2a-8a76-c4ac00bd70e3`, model `Gemini 4 Neon (High)` (`gemini-4-neon-high`)
- **Reviewer (B):** fresh fallback `Gemini 4 Neon (High)` via `invoke_subagent` (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - **Quota check (`agy usage --json`, 2026-12-08T02:41+01:00):** `Claude and GPT models` `3p-weekly` = `0%` (`remaining_fraction: 0`, resets `2026-12-12T12:10:26Z`), `3p-5h` = disabled. Pre-authorized fallback to `gemini-4-neon-high` via `invoke_subagent` selected.
  - **Reviewer conversation ID:** `09a2d3d6-62a7-425c-b636-9d574b443a72`
- **Worktree / Branch:** `/Users/mac02/dev/openbot` on branch `main`
- **Starting commit / Review base:** `8628d839d0a0e244471cf2f418009f3c1d8fb815` (with accepted Phase 04 `p04` working tree at digest `63a4fee075353cb013c13f3c5388fc1510bddab60637c05b96c62e7257f0ed4c`)
- **Prerequisite accepted artifacts:**
  - Phase 01 (`p01`): `ET-P01-B1-R2` PASS, digest `5c5ababd00596d8c2ab03b2e427d118090f044cbbd2638beb56b77c0ef0f0e2a`
  - Phase 02 (`p02`): `ET-P02-B1-R2` PASS, digest `d273becfc83b9f629a3a3b0741ece3744f4c98c32361841514b0e6d04b851c26`
  - Phase 03 (`p03`): `ET-P03-B1-R2` PASS, digest `f2705930101b661d49a9fddefb72f467aae073d03b1b5772493308eb54d606bc`
  - Phase 04 (`p04`): `ET-P04-B1-R1` PASS, digest `63a4fee075353cb013c13f3c5388fc1510bddab60637c05b96c62e7257f0ed4c`
- **Snapshot exclusions:** `plan/07-external-event-triggers/phases/p01/docs` `plan/07-external-event-triggers/phases/p02/docs` `plan/07-external-event-triggers/phases/p03/docs` `plan/07-external-event-triggers/phases/p04/docs` `plan/07-external-event-triggers/phases/p05/docs` `plan/07-external-event-triggers/COORDINATION.md`
- **Owned resources:** Local PostgreSQL (`localhost:5432`) disposable test databases via `own_database()` / `test_pool()` / isolated check database, plus ephemeral loopback HTTP servers.
- **Current status:** `accepted in phase` (`ET-P05-B1-R2` PASS, digest `80cb37255bde6c6ccc8e9897de9203cd37e20fae8d2b321fbc68dfda2ca5f78e`; Reviewer B killed at phase acceptance)

## Original Requirements
- `/Users/mac02/dev/openbot/plan/07-external-event-triggers/README.md`
- `/Users/mac02/dev/openbot/plan/07-external-event-triggers/05-integration-verification-and-operations.md`
  - **Batch 05A — End-to-end and adversarial verification suite** (`src/adapters/persistence/workflow/external_triggers_e2e_tests.rs`):
    1. **Adversarial webhook security suite:** forged HMAC signatures, truncated headers, replayed timestamps (>5 min), duplicate delivery IDs, oversized bodies, malformed JSON, and cross-company `company_slug`/`endpoint_key` swaps all fail closed with zero information disclosure.
    2. **End-to-end change-watcher + workflow journey:** watcher polls scripted HubSpot/GitHub-style API -> baseline poll seeds 10 existing items with 0 runs -> second unchanged poll admits 0 runs -> third poll adds 1 new deal -> admits 1 deterministic workflow run with only the net-new deal -> item marked `reported` -> fourth poll admits 0 runs.
    3. **Competing-claimants concurrency suite:** concurrent webhook deliveries with identical `idempotency_key` admit exact 1 run; concurrent `ChangeWatchWorker` instances racing on due watchers execute 1 fetch and preserve consistent `watch_seen_items`; concurrent secret rotation + active webhook ingress drops zero valid requests.
    4. **Blueprint portability & sandbox wall:** export/apply a department containing webhook triggers and change-watchers -> trigger configs port cleanly, secrets never export, imported webhooks start paused, and sandbox companies never execute live change-watch polls.
  - **Batch 05B — Operator docs and final full-suite gate:**
    - Document webhook verification headers, secret rotation runbook, rate-limit tuning, and change-watcher best practices in `docs/workflow-operations.md` and `docs/deploy.md` (naming only configuration keys the application actually reads and never promising startup validation that does not exist).
    - Refresh Trail index (`trail build`) and run `trail check`.
    - Run the final full verification suite (`cargo fmt --check`, `git diff --check`, `python3 scripts/check-integration-docs.py`, and all runnable gates of `./scripts/check.sh` including full database-backed Rust test suite and budget scripts), explicitly recording any environment-unavailable prerequisites as `NOT EXERCISED`.

## Architecture Gate Decisions (Revision 2 — `ET-P05-G1-R2`)

> **Revision history:**
> - **r1 (`ET-P05-G1-R1`, REVISE):** Reviewed in `REVIEW.md` (`ET-P05-G1-R1-N1`, defects `F1`–`F2`, suggestions `S1`–`S2`).
> - **r2 (`ET-P05-G1-R2`):** Resolves `F1` (corrects live code bounds in `docs/workflow-operations.md`: `max(60, 4 * max_runs_per_minute)` in-memory ingress limiter + `max_runs_per_minute` `1..=600` admission cap + default `32` active-run ceiling, fail-closed `tolerance_seconds` outside `10..=3600`, two-tier `1 MiB` pre-auth vs per-trigger `max_payload_bytes` default `256 KiB` / `1 KiB..=1 MiB` post-signature body limits, and `10,000` default / `100..=100,000` `max_seen_items` LRU cap with `30`-day default retention pruned in `1,024`-row batches vs `5,000` `MAX_TRACKED_REMOVAL_ITEMS` when `track_removals = true`), resolves `F2` (precise adversarial 413 pre-auth `> 1 MiB` vs post-sig `> 256 KiB`, exact `{"accepted":false,"error":"Webhook verification failed"}` payload, `standalone_router(...with_policy(...))` for sandbox ingress, Desk A manager `404` on Desk B watcher `DELETE`, `sample_headers: Option<String>` pre-parse check placed after `ws.resolve_scope` returning `Ok(Html(pages::trigger_dry_run_error_fragment(...)))`, plus explicit unit assertions for `truncate_utf8`, depth `> 32` fail-closed scrub, and pre-parse dry-run cap), and adopts `S1`–`S2`.

### `ET-P05-D1` / r2 — E2E, Adversarial, Concurrency & Portability Suite (`external_triggers_e2e_tests.rs`) (`F2`)
- **Decision:** Add `src/adapters/persistence/workflow/external_triggers_e2e_tests.rs` (wired into `src/adapters/persistence/workflow/tests.rs`) implementing 4 focused DB-backed E2E tests under the `external_triggers_e2e_` family:
  1. `external_triggers_e2e_adversarial_webhook_security_and_admission`:
     - Drives real HTTP `POST /hooks/{company_slug}/{endpoint_key}` through `routes::webhooks::triggers::standalone_router` (and a sandbox-policy `standalone_router` wired with `WebhookIngressService::with_policy(...)`) backed by real `PostgresPersistence` + `WebhookTriggerWorker`.
     - Asserts uniform `401` with exact JSON body `{"accepted":false,"error":"Webhook verification failed"}` (zero existence/state leak) for forged HMAC, truncated/missing signature header, oversized signature header (`> 2048 B`), replayed timestamp (`> 300 s`), cross-company `(company_b.slug, trigger_a.endpoint_key)` swap, paused trigger, unknown endpoint, and sandbox company policy.
     - Asserts both body-limit tiers: raw oversized body `> 1 MiB` (`MAX_INBOUND_EVENT_PAYLOAD_BYTES`) fails pre-auth with `413` and 0 DB rows, AND signed body `> max_payload_bytes` (`256 KiB` default, `< 1 MiB`) fails post-signature with `413` and 0 DB rows; signed malformed JSON returns `400` with 0 DB rows; duplicate `webhook-id` returns `202` idempotent dedup with exact 1 `workflow_webhook_deliveries` row and exact 1 admitted `workflow_runs` row; valid signed delivery flows through `WebhookTriggerWorker` -> `workflow_runs` with exact filtered/projected input.
  2. `external_triggers_e2e_change_watcher_crm_journey_and_refusal_work_queue`:
     - Scripted local HTTP API serving 10 initial deals (`DEAL-01`..`DEAL-10`) in `ItemCollection` mode (`seed_without_firing = true`).
     - Poll 1 (`baseline_seeded`): seeds 10 rows in `watch_seen_items`, admits 0 runs.
     - Poll 2 (unchanged 10 deals): `no_change`, admits 0 runs.
     - Poll 3 (11 deals, adding net-new `DEAL-11`): `changed`, admits exact 1 deterministic `workflow_runs` row whose stored input contains ONLY `DEAL-11` (and NOT `DEAL-01`..`DEAL-10`), atomically marking `DEAL-11` `'reported'` in `watch_seen_items`.
     - Poll 4 (same 11 deals): `no_change`, admits 0 additional runs.
     - Also verifies `ET-P04-B1-R1-S3`: recording a `refused` watcher poll surfaces in `/ui/work` `team_work` `BindingRefusal`.
  3. `external_triggers_e2e_competing_claimants_and_live_secret_rotation`:
     - **Duplicate webhook burst + competing `WebhookTriggerWorker`s:** 8 concurrent signed ingress requests with identical `idempotency_key` all return `202`, persist exact 1 delivery row, and 2 competing `WebhookTriggerWorker` instances racing to claim it admit exact 1 `workflow_runs` row.
     - **Competing `ChangeWatchWorker`s:** 2 concurrent `ChangeWatchWorker` instances race via a `tokio::sync::Barrier` on a due watcher against a hit-counting local HTTP server -> exact 1 upstream HTTP fetch, consistent `watch_seen_items`, exact 1 admitted run.
     - **Concurrent secret rotation + active ingress:** While rotating the webhook secret (`1h` grace window) concurrently with an active burst of requests signed with both the old (secondary) secret and new (primary) secret, 0 valid requests fail (`100%` return `202`), while an unrelated secret returns `401`.
  4. `external_triggers_e2e_blueprint_portability_sandbox_wall_and_cross_unit_rbac`:
     - Exports a department Blueprint containing a webhook trigger (with encrypted primary + secondary secrets) and a change-watcher.
     - Asserts exported Blueprint contains zero secret material/envelopes and retains full trigger config.
     - Applies the Blueprint to a fresh target company/department via `BlueprintApply`: asserts both triggers port cleanly, imported webhook starts `paused` with `has_primary_secret == false`, refuses activation until rotated, rejects ingress with uniform `401` while paused/secretless, and accepts signed ingress after rotation + activation.
     - Asserts sandbox company (`CompanyExecutionPolicy::allows_external_triggers == false`) blocks live `ChangeWatchWorker` polls and watcher dry runs with 0 outbound HTTP calls and rejects inbound webhooks with uniform `401` and 0 DB rows.
     - Covers `ET-P04-B1-R1-S3` completely: asserts Desk A manager receives `404` on Desk B watcher routes (`GET`, `DELETE`, `POST .../toggle`, `POST .../dry-run`, `POST .../items/reset-skipped`) and webhook `POST .../toggle` / `POST .../dry-run` through the real Axum `/ui/triggers` router.

### `ET-P05-D2` / r2 — Phase 04 Non-Blocking Hardening (`ET-P04-B1-R1-S1`, `S2`, `F2`)
- **Decision:** Fold Reviewer B's two small Phase 04 hardening items with explicit focused assertions:
  1. `src/adapters/persistence/workflow/triggers_admin.rs`:
     - In `truncate_utf8(input, max_bytes)`, reserve `'…'.len_utf8()` (`3` bytes) instead of `1` byte (and handle `max_bytes < 3` cleanly) so truncated previews strictly satisfy `preview.len() <= max_bytes` (exact `<= 512 B` even for multi-byte UTF-8).
     - In `sanitize_json_preview`, run `crate::adapters::redaction::redact_json(&mut val, None)` before `scrub_sensitive_keys(&mut val, 0)` and enforce a recursion depth limit (`MAX_SCRUB_DEPTH = 32`, replacing deeper subtrees with `"[redacted]"`).
     - Add focused unit assertions in `triggers_admin.rs` (or `ui_triggers_tests.rs`) covering multi-byte UTF-8 `truncate_utf8` exact `<= 512 B` bound AND `sanitize_json_preview` depth `> 32` fail-closed redaction.
  2. `src/adapters/http/routes/ui_triggers.rs`:
     - In `dry_run_webhook`, AFTER `ws.resolve_scope(Some(query.company_id)).await?` and BEFORE `serde_json::from_str`, check `form.sample_payload.len() > MAX_DRY_RUN_PAYLOAD_BYTES` (`64 KiB`) and unwrapped `raw.len() > MAX_DRY_RUN_HEADERS_BYTES` (`8 KiB`) on `form.sample_headers: Option<String>`, returning `Ok(Html(pages::trigger_dry_run_error_fragment(...)))` (matching the existing HTMX error-fragment contract) without parsing oversized JSON.
     - Add a focused route assertion in `ui_triggers_tests.rs` verifying oversized payload and oversized headers return the dry-run error fragment cleanly without mutating DB state.

### `ET-P05-D3` / r2 — Operator Documentation (`docs/workflow-operations.md`, `docs/deploy.md`) (`F1`, `S1`)
- **Decision:**
  1. Update `docs/workflow-operations.md`:
     - Add `change_watch_lag_seconds`, `change_watchers_auto_paused`, and `webhook_deliveries_dead_letter_last24h` to the `workflow_*` gauges table.
     - Add an **External event triggers (signed webhooks and change-watchers)** section accurately matching live code:
       - Exact ingress route `POST /hooks/{company_slug}/{endpoint_key}` and uniform `401` (`{"accepted":false,"error":"Webhook verification failed"}`) fail-closed posture.
       - All 5 verifier presets and exact headers (`StandardWebhooksV1`: `webhook-id`, `webhook-timestamp`, `webhook-signature`; `StripeV1`: `stripe-signature`; `GitHubSha256`: `x-hub-signature-256`, `x-github-delivery`; `LinearSha256`: `linear-signature` + JSON `webhookTimestamp`; `GenericHmacSha256`: configurable header/timestamp/encoding) with exact code-owned bounds: `MAX_INBOUND_EVENT_PAYLOAD_BYTES = 1 MiB` pre-auth (`413`), per-trigger `max_payload_bytes` (default `256 KiB`, configurable `1 KiB..=1 MiB`) post-signature (`413`), `MAX_SIGNATURE_HEADER_BYTES = 2048 B`, `DEFAULT_TOLERANCE_SECONDS = 300 s`, and `tolerance_seconds` outside `10..=3600` failing closed (`401`).
       - Secret custody & rotation runbook (`/ui/triggers`, `enc:v2` in `workflow_webhook_triggers` via `CREDENTIAL_ENCRYPTION_KEYS` / `CREDENTIAL_ENCRYPTION_ACTIVE_VERSION`, UI presets `0h`/`1h`/`24h`/`72h` with server cap `0..=168 h`, Blueprint-imported webhooks starting paused without secrets, KEK rotation coverage).
       - Rate-limit controls & ceilings: per-trigger transactional admission cap `max_runs_per_minute` (`1..=600`), in-memory ingress rate limiter `max(60, 4 * max_runs_per_minute)` req/min capped at `4096` tracked triggers (`429` with `Retry-After`), plus per-company active workflow run ceiling (default `32`).
       - Change-watcher best practices: read-only non-approval HTTP/MCP/integration operations, 5m–24h cadence, `seed_without_firing` on initial setup, `WholeSnapshotHash` vs `ItemCollection` + `ignore_paths`, `500`-item per-poll cap, `max_seen_items` LRU cap (default `10,000`, configurable `100..=100,000`, `30`-day default retention, pruned in `1,024`-row batches; `5,000`-item `MAX_TRACKED_REMOVAL_ITEMS` cap when `track_removals = true`), `64 KiB` diff payload cap, `3`-auth-failure auto-pause surfacing on `/ui/work`, and zero-mutation dry runs.
       - Exact emitted counters (`webhook_triggers_received_total`, `webhook_signature_failed_total`, `webhook_triggers_rate_limited_total`, `change_watch_polls_total{outcome}`) and the 3 `workflow_*` gauges.
  2. Update `docs/deploy.md`:
     - Add an **External event triggers** section naming ONLY real startup-read config keys (`APP_DOMAIN_NAME`, `CREDENTIAL_ENCRYPTION_KEYS`, `CREDENTIAL_ENCRYPTION_ACTIVE_VERSION`, `RUST_LOG` retaining `monitoring::counter=info,monitoring::gauge=info`, `WORKFLOW_WORKER_SLOTS`, `DATABASE_MAX_CONNECTIONS`), noting `workflow_webhook_triggers` primary/secondary `enc:v2` secrets are part of the existing KEK rotation inventory, that webhook signing secrets and per-trigger limits are database-managed per company (no extra deployment env vars), and that startup does not probe remote webhook providers or watcher origins.

### `ET-P05-D4` / r2 — Trail Refresh & Final Full Verification Gate (`S2`)
- **Decision:**
  - Refresh `.trail/` index via `trail build` and verify `trail check`.
  - Run the final full verification suite against a fresh disposable PostgreSQL database:
    - `cargo fmt --all -- --check`
    - `git diff HEAD --check`
    - `python3 scripts/check-integration-docs.py`
    - `python3 scripts/integration-boundary.py` & `python3 scripts/tests/integration-boundary.py`
    - `python3 scripts/workflow-sample-boundary.py` & `python3 scripts/tests/workflow-sample-boundary.py`
    - Fast host-runnable `./scripts/check.sh` script gates (`scripts/tests/check-runner.py`, `scripts/tests/deploy.sh`, `scripts/tests/credential-key-rotation.sh`, `scripts/tests/knowledge-model-prepare.py`, `scripts/tests/doop-test.py`, `scripts/tests/workflow-evidence.py`, `scripts/check-workflow-evidence.py --available-manifests`, plus `node --test` frontend/doop protocol suites if `node` is installed)
    - `env SQLX_OFFLINE=false cargo sqlx migrate run`
    - `env SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`
    - `env SQLX_OFFLINE=true cargo check --locked --offline --all-targets`
    - `env SQLX_OFFLINE=true cargo clippy --locked --all-targets -- -D warnings`
    - Full database-backed Rust test suite: `cargo test --locked --offline --all-targets` (all 5900+ lib/bin/integration tests + `external_triggers_e2e_`)
    - Budget gates: `scripts/stack-budget.sh --offline`, `scripts/lease-budget.sh --offline`, `scripts/blueprint-hold-budget.sh --offline`
  - Record any host-unavailable gates of `./scripts/check.sh` (e.g., `tailwindcss` missing for `check-css.sh`, `rg` missing for `transport-boundary-check.sh`, Linux network isolation on macOS, Docker/Chromium/model artifacts if absent on host) honestly as `NOT EXERCISED` with exact reasons in `ET-P05-B1-R*.evidence.json`.

## Contract Impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `src/adapters/persistence/workflow/external_triggers_e2e_tests.rs`, `src/adapters/persistence/workflow/tests.rs` | `routes::webhooks`, `WebhookIngressService`, `WebhookTriggerWorker`, `ChangeWatchWorker`, `BlueprintApply`, `ui_triggers` | Real Postgres + real Axum + competing claimants + sandbox wall + Blueprint portability; zero leaked DBs | `external_triggers_e2e_`, `source_modules` |
| `src/adapters/persistence/workflow/triggers_admin.rs`, `src/adapters/http/routes/ui_triggers.rs` | Delivery inspector preview & webhook dry-run route | Exact `<= 512 B` UTF-8 truncation, `redact_json` before bounded-depth scrub, pre-parse byte cap | `ui_triggers_authoring_`, `triggers_inspector_and_dry_run_` |
| `docs/workflow-operations.md`, `docs/deploy.md` | Operators, `scripts/check-integration-docs.py` | Only real startup-read config keys; accurate headers, rotation, rate limits, watcher limits & metrics | `check-integration-docs.py` |

## Acceptance Mapping

| Criterion | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| AC1: Adversarial webhook security & E2E admission | `routes/webhooks/triggers.rs`, `ingress.rs`, `verifiers.rs`, `webhook_trigger_worker.rs` | Forged HMAC, truncated/oversized signature, stale timestamp, cross-company swap, paused trigger, unknown endpoint, and sandbox company all return uniform `401` with 0 DB rows; oversized body (`> 1 MiB` pre-auth & `> 256 KiB` post-sig) -> `413`; malformed JSON -> `400`; duplicate `webhook-id` -> `202` dedup with 1 run; valid signed webhook admits 1 run with projected input | `logs/ET-P05-B1-R1-verify.txt` (`external_triggers_e2e_adversarial_webhook_security_and_admission` PASS) | PASS (`ET-P05-B1-R2-N1`) |
| AC2: E2E change-watcher CRM journey & refusal visibility | `change_watch_worker.rs`, `change_watch_fetch.rs`, `change_watchers.rs`, `attention.rs` | 10-item baseline seeds 0 runs -> unchanged poll admits 0 runs -> +1 new deal admits 1 run with ONLY net-new deal and marks `'reported'` -> 4th poll admits 0 runs; refused poll surfaces in `/ui/work` `BindingRefusal` | `logs/ET-P05-B1-R1-verify.txt` (`external_triggers_e2e_change_watcher_crm_journey_and_refusal_work_queue` PASS) | PASS (`ET-P05-B1-R2-N1`) |
| AC3: Competing-claimants concurrency & live rotation | `WebhookIngressService`, `WebhookTriggerWorker`, `ChangeWatchWorker`, `triggers_admin` | 8 concurrent duplicate webhook deliveries + 2 competing workers admit exact 1 run; 2 competing `ChangeWatchWorker`s execute exact 1 HTTP fetch & preserve `watch_seen_items`; concurrent secret rotation drops 0 valid primary/secondary requests | `logs/ET-P05-B1-R1-verify.txt` (`external_triggers_e2e_competing_claimants_and_live_secret_rotation` PASS) | PASS (`ET-P05-B1-R2-N1`) |
| AC4: Blueprint portability, sandbox wall & cross-unit RBAC | `blueprint/export.rs`, `blueprint_apply/triggers.rs`, `ui_triggers.rs`, `CompanyExecutionPolicy` | Exported Blueprint has 0 secrets and retains trigger configs; applied webhook starts paused/secretless and works after rotation; sandbox blocks webhooks & watchers with 0 outbound HTTP; Desk A manager gets `404` on Desk B watcher (`GET`/`DELETE`/`toggle`/`dry-run`/`reset-skipped`) & webhook `toggle`/`dry-run` routes | `logs/ET-P05-B1-R1-verify.txt` (`external_triggers_e2e_blueprint_portability_sandbox_wall_and_cross_unit_rbac` PASS) | PASS (`ET-P05-B1-R2-N1`) |
| AC5: Phase 04 hardening (`S1`–`S2`) & operator docs | `triggers_admin.rs`, `ui_triggers.rs`, `docs/workflow-operations.md`, `docs/deploy.md` | Exact `<= 512B` UTF-8 truncation, `redact_json` + bounded-depth (`32`) scrub, pre-parse dry-run byte cap; operator docs accurate & pass `check-integration-docs.py` | `logs/ET-P05-B1-R2-verify.txt` & `logs/ET-P05-B1-R1-verify.txt` (`ET-P05-B1-R1-F1` docs accuracy patched, `triggers_preview_` 1/1, `ui_triggers_authoring_` 2/2, `triggers_inspector_and_dry_run_` 1/1, `check-integration-docs.py` PASS) | PASS (`ET-P05-B1-R2-N1`) |
| AC6: Trail refresh & final full verification suite | `.trail/`, `cargo fmt`, `clippy`, `sqlx prepare`, full `cargo test --all-targets`, budget scripts | `trail build`/`trail check` clean; 5,870/5,870 non-cloudroom-plugin `--lib` tests PASS at stock 2048 KiB stack (0 stack overflows) + `--bins --tests` (`source_modules` 8/8) + `lease-budget.sh` (139/139) + `blueprint-hold-budget.sh` (5/5, `Removals x384: 7.06ms/unit <= 8.00ms`) + fixed cross-cutting `room_reason_codes_from_every_producer_have_words` & `production_workers_stop_on_the_shutdown_token` PASS; host-unavailable CI checks disclosed transparently as `NOT EXERCISED` | `logs/ET-P05-B1-R2.evidence.json`, `logs/ET-P05-B1-R2-verify.txt`, `logs/ET-P05-B1-R1-verify.txt`, `logs/ET-P05-B1-R1-budgets.txt` | PASS (`ET-P05-B1-R2-N1`; partial host tools disclosed) |

## Check Results
- **Architecture Gate `ET-P05-G1-R1`:** `REVISE` (`ET-P05-G1-R1-N1`, defects `F1`–`F2`, suggestions `S1`–`S2`; all addressed in `ET-P05-D1`..`D4` rev 2 and `COORDINATION.md` cleanup).
- **Architecture Gate `ET-P05-G1-R2`:** `PASS` (`ET-P05-G1-R2-N1`, baseline digest `63a4fee075353cb013c13f3c5388fc1510bddab60637c05b96c62e7257f0ed4c`).
- **Batch `ET-P05-B1-R1`:** `FAIL` (`ET-P05-B1-R1-N1`, digest `d1531a5fcd555cf6928ddb63fad2148c4a1e1dfd74b81263b44709d59f14cca3`, 1 docs-only blocking defect `ET-P05-B1-R1-F1` in `docs/workflow-operations.md` + 1 suggestion `S1`; all Rust code, E2E tests, hardening, cross-cutting fixes, and `docs/deploy.md` confirmed clean).
- **Batch `ET-P05-B1-R2`:** **`PASS`** (`ET-P05-B1-R2-N1`, frozen digest `80cb37255bde6c6ccc8e9897de9203cd37e20fae8d2b321fbc68dfda2ca5f78e`, 0 blocking defects). Resolved `ET-P05-B1-R1-F1` in `docs/workflow-operations.md` and adopted `ET-P05-B1-R1-S1` (`scripts/blueprint-hold-budget.sh --offline` **5/5 PASS**, `Removals x384: 7.06ms/unit`). Evidence manifest `logs/ET-P05-B1-R2.evidence.json` (`PASS: 4`, `FAIL: 0`, `NOT EXERCISED: 4`). Phase 05 Reviewer B killed at phase acceptance.
