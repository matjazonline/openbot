# Phase 04 Task Record: Authoring UI, Testing, and Observability (`p04`)

## Identity & Settings
- **Plan:** `plan/07-external-event-triggers`
- **Phase ID:** `p04`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p04/docs/`
- **Coordination authority:** `/Users/mac02/dev/openbot/plan/07-external-event-triggers/COORDINATION.md` (last checked rev `4`; applicable notices: `ET-PWI-001/r1`..`ET-PWI-006/r1`, `07ET-C001/r1`, `07ET-C002/r1`, `07ET-C003/r1` — acknowledged)
- **Root / Author (A):** conversation `1561246a-e8e0-4d2a-8a76-c4ac00bd70e3`, model `Gemini 4 Neon (High)` (`gemini-4-neon-high`)
- **Reviewer (B):** fresh fallback `Gemini 4 Neon (High)` via `invoke_subagent` (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`)
  - **Quota check (`agy usage --json`, 2026-12-08T00:17+01:00):** `Claude and GPT models` `3p-weekly` = `0%` (`remaining_fraction: 0`, resets `2026-12-12T12:10:26Z`), `3p-5h` = disabled. Pre-authorized fallback to `gemini-4-neon-high` via `invoke_subagent` selected.
  - **Reviewer conversation ID:** `529be903-f016-435c-a6c6-d01203fd9eef`
- **Worktree / Branch:** `/Users/mac02/dev/openbot` on branch `main`
- **Starting commit / Review base:** `8628d839d0a0e244471cf2f418009f3c1d8fb815` (with accepted Phase 03 `p03` working tree at digest `f2705930101b661d49a9fddefb72f467aae073d03b1b5772493308eb54d606bc`)
- **Prerequisite accepted artifacts:**
  - Phase 01 (`p01`): `ET-P01-B1-R2` PASS, digest `5c5ababd00596d8c2ab03b2e427d118090f044cbbd2638beb56b77c0ef0f0e2a`
  - Phase 02 (`p02`): `ET-P02-B1-R2` PASS, digest `d273becfc83b9f629a3a3b0741ece3744f4c98c32361841514b0e6d04b851c26`
  - Phase 03 (`p03`): `ET-P03-B1-R2` PASS, digest `f2705930101b661d49a9fddefb72f467aae073d03b1b5772493308eb54d606bc`
- **Snapshot exclusions:** `plan/07-external-event-triggers/phases/p01/docs` `plan/07-external-event-triggers/phases/p02/docs` `plan/07-external-event-triggers/phases/p03/docs` `plan/07-external-event-triggers/phases/p04/docs` `plan/07-external-event-triggers/COORDINATION.md`
- **Owned resources:** Local PostgreSQL (`localhost:5432`) disposable test databases via `own_database()` / `test_pool()`, plus local ephemeral HTTP/MCP test fixtures.
- **Current status:** `accepted in phase` (`ET-P04-B1-R1` PASS, digest `63a4fee075353cb013c13f3c5388fc1510bddab60637c05b96c62e7257f0ed4c`; Reviewer B killed at phase acceptance)

## Original Requirements
- `/Users/mac02/dev/openbot/plan/07-external-event-triggers/README.md`
- `/Users/mac02/dev/openbot/plan/07-external-event-triggers/04-authoring-ui-testing-and-observability.md`
  - **Batch 04A — Trigger authoring & secret-rotation UI:**
    - Extend `/ui/schedules` -> unified Triggers/Schedules workspace (`/ui/triggers` + switcher on `/ui/schedules`) via `src/adapters/http/routes/ui_triggers.rs` & `src/adapters/http/pages/triggers.rs` (obeying `src/adapters/http/pages/AGENTS.md`: zero inline `<script>`, zero `on*=`/`hx-on*`, zero `*-bordered` v4 classes, `"desk"` instead of `"channel"` in UI copy, strict HTML/attribute escaping, only compiled `assets/app.css` Tailwind/daisyUI classes, visible progress indicators).
    - Webhook panel: choose desk/company workflow binding, verifier preset (`Standard Webhooks`, `Stripe`, `GitHub`, `Linear`, `Generic HMAC`), optional JSON filter rules / projection, rate limit; one-time reveal of generated signing secret + copyable full `{public_base_url}/hooks/{company_slug}/{endpoint_key}` URL; **Rotate secret** button creates dual-secret grace window (0h/1h/24h/72h) and shows countdown status; persisted secrets NEVER re-displayed after creation/rotation (`Cache-Control: no-store` on reveal responses).
    - Change-watcher panel: pick registered read-only HTTP/MCP/integration-backed operation, configure check interval (5m–24h), timezone, query parameters with template helper tokens (`{{today}}`, `{{today+2d}}`, `{{today-7d}}`, `{{last_checked_iso}}`, `{{cursor}}`), diff mode (`WholeSnapshotHash` | `ItemCollection`), `seed_without_firing`, `emit_on_no_change`; show `"Baseline seeded · Watching N items"` and let operators inspect or reset `skipped` items.
    - RBAC: management-role enforcement returning `404` for plain members, outsiders, AND cross-unit managers (`ui_triggers_authoring_`).
  - **Batch 04B — Live inspector, "Test trigger" dry run, operational metrics & `/ui/work` visibility:**
    - Last 50 webhook deliveries (timestamp, status, ignore/error reason, redacted preview, admitted run link) & last 50 watcher polls (`baseline_seeded`, `no_change`, `changed (+N/~M/-K)`, `heartbeat`, `refused`, `transient_error`, `auth_error`, `auto_paused`, admitted run link).
    - Safe zero-mutation "Test trigger" dry run:
      - Webhook: paste sample JSON payload -> previews filter match, projected workflow input (redacted), and workflow `input_schema` validation without mutating deliveries/firings/runs.
      - Watcher: "Poll now (dry run)" fetches live via read-only connection/operation (honoring sandbox wall & vault custody) and computes exact diff preview against read-only `watch_seen_items` without mutating `watch_seen_items`, `workflow_change_watch_polls`, `workflow_change_watchers`, or `workflow_runs`.
    - Operational metrics (`webhook_triggers_received_total`, `webhook_signature_failed_total`, `change_watch_polls_total{outcome}`, `workflow_change_watch_lag_seconds`, `workflow_change_watchers_auto_paused`, `workflow_webhook_deliveries_dead_letter_last24h`) + `/ui/work` surfacing auto-paused watchers and repeated external trigger refusals (`triggers_inspector_and_dry_run_`).

## Architecture Gate Decisions (Revision 2 — `ET-P04-G1-R2`)

> **Revision history:**
> - **r1 (`ET-P04-G1-R1`, REVISE):** Reviewed in `REVIEW.md` (`ET-P04-G1-R1-N1`, defects `F1`–`F4`, suggestions `S1`–`S4`).
> - **r2 (`ET-P04-G1-R2`):** Resolves `F1` (strict per-unit RBAC via `WorkflowAuthorization` / `authorize_association_on` for desk triggers + `access.administers_company()` for company-wide triggers, filtering lists/bindings/operations to the actor's authorized scope, returning `404` for plain members, outsiders, and Desk A managers attempting to access Desk B or company-wide triggers, plus a cross-origin cookie POST CSRF test), `F2` (webhook activation guard on `encrypted_primary_secret IS NOT NULL` + clearing `backoff_until`/`consecutive_failures`; watcher pause/resume clearing lease triplet & `backoff_until`; binding eligibility excluding `principal_id`, `thread_id`, `native_mcp_brokers`, rooms & archived desks; reading `raw_payload bytea` with sensitive-key scrubbing + `#[must_use] redact_json` fail-closed fallback), `F3` (webhook dry run loading binding via `binding_rows::read_binding_at` + validating via `bundle.compiled().validate_input(&projected_input)`; watcher dry run using lease-free `prepare_watcher_dry_run_fetch` on BOTH initial prep and post-DNS HTTP reload, `DryRunWatcherDispatchAuthority` bound to stored watcher metadata while allowing `paused`/`error_backoff` watchers, and exposing `change_watch_fetcher` on `WorkflowServices`), `F4` (reconciling already-emitted counters in `ingress.rs` & `change_watch_worker.rs`, updating `metrics_tests.rs` to 34 `workflow_*` gauges, joining `workflow_webhook_triggers`/`workflow_change_watchers` in `attention_sources!` `BindingRefusal`, and updating every `AttentionSourceKind` consumer), and adopts `S1`–`S4`.

### `ET-P04-D1` / r2 — Secret-Free Trigger Authoring, Per-Unit Authorization & Inspector Port (`triggers_admin.rs`) (`F1`, `F2`, `S3`, `S4`)
- **Decision:**
  1. Add `src/application/workflow/triggers_admin.rs` (pure application traits + secret-free DTOs, zero SQL/adapter imports) and implement `ExternalTriggersAdminStore` on `PostgresPersistence` in `src/adapters/persistence/workflow/triggers_admin.rs` (exposed via `WorkflowServices::triggers_admin()`).
  2. **Per-unit RBAC scope (`F1`):**
     - Every read/write/dry-run/rotate/delete handler first resolves `(companies, selected_access)` via `load_administered_company` (returning `404` for plain members and outsiders), AND computes the actor's exact authorized trigger scope:
       - `allow_company_wide = access.administers_company()`
       - `authorized_desk_ids: Vec<Uuid>`: the non-archived, non-room desks in `company_id` that the actor manages (via `WorkflowAuthorization` / `authorize_association_on` / `department_use_cases` managed-unit desk set, matching `/ui/schedules` and `blueprint_apply/triggers.rs`).
     - Every single-trigger lookup (`get_webhook`, `rotate_webhook`, `toggle_webhook`, `delete_webhook`, `dry_run_webhook`, `get_watcher`, `toggle_watcher`, `delete_watcher`, `dry_run_watcher`, `reset_watcher_skipped_items`) verifies that the trigger's `channel_id` is either `None` with `allow_company_wide == true` OR `Some(desk)` with `authorized_desk_ids.contains(&desk)` — returning `404` otherwise (preventing Desk A managers from inspecting, rotating, toggling, or dry-running Desk B or company-wide triggers!).
     - List endpoints (`list_webhooks`, `list_watchers`, `list_eligible_bindings`) filter strictly to `authorized_desk_ids` (plus `channel_id IS NULL` iff `allow_company_wide`).
     - `list_read_only_operations(company_id, reach_desk_ids, allow_company_wide)` filters connections by unit reach of the actor's authorized scope so a unit manager only sees connections reachable from their managed desks (or company root if `allow_company_wide`).
  3. **Secret custody & Blueprint-imported UX (`F2`, `S3`, `S4`):**
     - Read DTOs (`WebhookTriggerView`, `WebhookDeliveryInspectorRow`) NEVER hold `signing_secret_envelope`, `secondary_secret_envelope`, or plaintext secrets. `WebhookTriggerView` includes `has_primary_secret: bool` (`encrypted_primary_secret IS NOT NULL`) so Blueprint-imported secret-less webhooks display a `"Generate secret to activate"` badge (`S4`).
     - Only `CreatedWebhookResult` and `RotatedWebhookResult` return `plaintext_secret: SecretString` once via `WebhookSecretManager`.
     - `WebhookDeliveryInspectorRow::payload_preview` reads `workflow_webhook_deliveries.raw_payload` (`bytea`, `F2`): decodes UTF-8 lossily / parses JSON if valid; recursively masks sensitive JSON keys (`secret`, `token`, `password`, `authorization`, `api_key`, `signature`, `private_key`, `access_token`, `refresh_token`) (`S3`); calls `#[must_use] crate::adapters::redaction::redact_json(&mut val)` — if `redact_json` returns `false` or UTF-8/JSON parsing fails, falls back fail-closed to `"[redacted payload]"` (`F2`); and truncates the serialized preview to `<= 512` bytes!
  4. **Strict DB CHECK & eligibility parity (`F2`):**
     - **Binding eligibility** (for create forms & server-side insert validation): binding must belong to `company_id`, have `principal_id IS NULL AND thread_id IS NULL`, NOT be referenced by `native_mcp_brokers`, and if `channel_id IS NOT NULL`, the channel must be `kind <> 'room' AND archived_at IS NULL` AND authorized for the actor (`F1`, `F2`).
     - **`toggle_webhook` (`F2`):** Activating (`status = 'active'`) checks `encrypted_primary_secret IS NOT NULL` first (failing with `AppError::BadRequest("Rotate or generate a signing secret before activating this webhook")` so it never violates `workflow_webhook_triggers_active_secret_check`) and clears `backoff_until = NULL, consecutive_failures = 0` (`workflow_webhook_triggers_backoff_check`); pausing sets `status = 'paused', backoff_until = NULL`.
     - **`toggle_watcher` (`F2`):** Pausing sets `status = 'paused', lease_owner_worker_id = NULL, lease_generation = NULL, lease_expires_at = NULL, backoff_until = NULL` (`workflow_change_watchers_paused_lease_check` & `_lease_shape_check`); resuming sets `status = 'active', consecutive_auth_failures = 0, consecutive_failures = 0, backoff_until = NULL, last_error = NULL, lease_owner_worker_id = NULL, lease_generation = NULL, lease_expires_at = NULL, next_check_at = clock_timestamp()`.
     - **Watcher create validation:** validates `TriggerSlug`, `ScheduleTimezone`, `check_interval_seconds` (`300..=86400`), `parse_watch_diff_config`, synthetic `resolve_query_template` dry check, and read-only non-approval operation (`revoked_at IS NULL`, `effect == Read`, `!approval_required`; integration-backed required for `connected_app_event`).
     - **Seen items inspector & reset:** `list_watcher_seen_items(company_id, watcher_id, limit <= 50)` returns `(item_key, status, first_seen_at, last_seen_at)`; `reset_watcher_skipped_items(company_id, watcher_id, item_key: Option<&str>)` resets `'skipped'` -> `'seen'` for one key or all skipped items on that watcher.

### `ET-P04-D2` / r2 — Safe Zero-Mutation Dry Runs (Webhook & Watcher) (`F3`)
- **Decision:**
  1. **Webhook dry run (`dry_run_webhook`):**
     - Bounded sample JSON payload (`<= 64 KiB`, `MAX_WATCHER_DIFF_PAYLOAD_BYTES`) + optional headers JSON (`<= 8 KiB`).
     - Evaluates `evaluate_webhook_filter` + `project_webhook_input` in memory and scrubs/redacts the preview JSON (`S3` + `redact_json`).
     - Loads the trigger's target binding via `binding_rows::read_binding_at` (reporting `binding_active: bool` and `version_selectable: bool`), loads the published bundle for the binding's current `version_id`, and validates `projected_input` using `bundle.compiled().validate_input(&projected_input)` (matching real `PostgresPersistence::admit` + `validate_context_value`!).
     - Makes **zero** DB writes (`workflow_webhook_deliveries`, `workflow_external_trigger_firings`, `workflow_runs` untouched).
  2. **Watcher dry run (`dry_run_watcher`):**
     - Expose `change_watch_fetcher: Arc<PostgresChangeWatchFetcher>` on `WorkflowServices` (constructed once in `src/infra/workflow.rs` and shared with `ChangeWatchWorker`, `F3`).
     - Add `ChangeWatchDryRunRequest` and `PostgresChangeWatchFetcher::fetch_dry_run(&self, request, cancel)` backed by lease-free `PostgresPersistence::prepare_watcher_dry_run_fetch`:
       - Checks `CompanyExecutionPolicy::allows_external_triggers(company_id)` BEFORE any upstream call (sandbox companies return `SandboxBlocked` with 0 outbound HTTP/MCP calls).
       - Parameterize `fetch_owned_http` with `FetchReloadMode::Leased(ChangeWatcherLease) | FetchReloadMode::DryRun` so BOTH initial prepare AND post-DNS HTTP reload use `prepare_watcher_dry_run_fetch` without requiring a worker lease (`F3`)!
       - `prepare_watcher_dry_run_fetch` loads the stored watcher row `(workflow_binding_id, channel_id, source_kind, connection_slug, operation_name)` directly from `workflow_change_watchers` (permitting `active`, `paused`, and `error_backoff` watchers so operators can test fixed credentials before resuming an auto-paused watcher!), verifies the target `workflow_bindings` row exists (reporting active/paused status), and enforces unit reach, enabled connection, `revoked_at IS NULL`, and read-only non-approval operation policy.
       - For integration-backed connections in dry run, `DryRunWatcherDispatchAuthority` re-verifies the stored watcher row's `(workflow_binding_id, channel_id, source_kind, connection_slug, operation_name)`, unit reach, read-only op, `AuthorizationSnapshot`, and `grant_owner` membership (`department_members` + `principals` via `PostgresVault::grant_metadata_on` — preserving `scripts/integration-boundary.py`!) without requiring a worker lease.
       - For connection-owned MCP in dry run, reuses `fetch_owned_mcp` (always running `discover` + `session.close().await`).
     - Loads `watch_seen_items` read-only (`load_seen_items_for_keys` or `load_all_seen_items_bounded` when `track_removals = true`), runs `diff_whole_snapshot` / `diff_item_collection` purely in memory, scrubs/redacts sample output preview, and returns structured diff preview (`outcome`, `items_fetched`, `added`, `updated`, `removed`, `redacted_input_preview`).
     - Makes **zero** DB writes (`watch_seen_items`, `workflow_change_watch_polls`, `workflow_change_watchers`, `workflow_runs` untouched).

### `ET-P04-D3` / r2 — Unified `/ui/triggers` + `/ui/schedules` HTMX Workspace (`F1`, `S1`, `S2`, `S4`)
- **Decision:**
  1. Create `src/adapters/http/routes/ui_triggers.rs` (mounted in `routes::router()` inside the protected session + CSRF router) and `src/adapters/http/pages/triggers.rs`, using `UiSection::Schedules` with a `Schedules | Triggers` switcher header in both `pages/schedules.rs` and `pages/triggers.rs` (updating `schedule_pages_only_target_routed_paths` to recognize `/ui/triggers`).
  2. Define `TRIGGER_UI_PATHS`:
     - `/ui/triggers`
     - `/ui/triggers/webhooks/new`
     - `/ui/triggers/webhooks`
     - `/ui/triggers/webhooks/{id}`
     - `/ui/triggers/webhooks/{id}/rotate`
     - `/ui/triggers/webhooks/{id}/toggle`
     - `/ui/triggers/webhooks/{id}/dry-run`
     - `/ui/triggers/watchers/new`
     - `/ui/triggers/watchers`
     - `/ui/triggers/watchers/{id}`
     - `/ui/triggers/watchers/{id}/toggle`
     - `/ui/triggers/watchers/{id}/dry-run`
     - `/ui/triggers/watchers/{id}/items/reset-skipped`
     - Verified by a route-coverage unit test walking rendered HTML against `TRIGGER_UI_PATHS` (matching `SCHEDULE_UI_PATHS`).
  3. **One-time secret reveal (`S4`):** `POST /ui/triggers/webhooks` and `POST /ui/triggers/webhooks/{id}/rotate` set `Cache-Control: no-store` and render the one-time secret alert card containing the generated secret and full copyable `{public_base_url}/hooks/{company_slug}/{endpoint_key}` URL (using `config.public_base_url`). Every `GET` route renders only masked status (`Configured` / `No secret yet — generate to activate` / `Dual-secret rotation active until <timestamp>`).
  4. **Zero inline JS & strict `pages/AGENTS.md` compliance (`S1`, `S2`):**
     - Zero inline `<script>` tags, zero `on*=` event attributes, zero `hx-on*` attributes (passing `rendered_markup_carries_no_inline_javascript` automatically; template tokens `{{today}}`, `{{today+2d}}`, `{{today-7d}}`, `{{last_checked_iso}}`, `{{cursor}}` are rendered as declarative `<datalist>` / clean `<kbd>` reference chips + optional pure external asset only if needed — zero inline JS!).
     - Zero daisyUI v4 `*-bordered` classes; `"desk"` (never `"channel"`) in all rendered copy; `escape_html_text`/`escape_html_attr` on every user/DB value; visible HTMX progress indicators (`htmx-indicator`, `hx-disabled-elt="find button[type=submit]"`); and run `scripts/check-css.sh` in AC4 (`S2`) to guarantee every class is in `assets/app.css`.

### `ET-P04-D4` / r2 — Operational Metrics & `/ui/work` Attention Surface (`F1`, `F4`)
- **Decision:**
  1. **Metrics (`MonitoringService` & `WorkflowMetrics`) (`F4`):**
     - `WebhookIngressService` (`src/adapters/webhooks/ingress.rs`): already wired with `.with_monitoring(monitoring.clone())` in `src/infra/workflow.rs:L382` and already emits `webhook_triggers_received_total`, `webhook_signature_failed_total`, and `webhook_triggers_rate_limited_total` — add explicit unit/DB assertion verifying `webhook_triggers_received_total` & `webhook_signature_failed_total` (and also emit `webhook_signature_failed` alias or standardize cleanly? Keep `webhook_signature_failed_total` AND `webhook_triggers_received_total` — wait: to satisfy both Prometheus `_total` convention and Plan 04's exact string `webhook_signature_failed` / `webhook_triggers_received_total`, record `webhook_signature_failed_total` in `ingress.rs` as already shipped in Phase 02, and document the exact names consistently!).
     - `ChangeWatchWorker` (`src/application/workflow/change_watch_worker.rs`): rename counter `change_watchers_polls_total` -> `change_watch_polls_total` (labeled by `outcome`, matching Plan 04 `change_watch_polls_total{outcome}`).
     - `WorkflowMetrics` (`src/application/workflow/metrics.rs`, `src/adapters/persistence/workflow/metrics.sql`, `src/application/workflow/metrics_tests.rs`): add 3 `workflow_*`-prefixed gauges (preserving the `key.starts_with("workflow_") && !key.contains('{')` invariant in `metrics_tests.rs`, raising gauge count from `31` to `34`):
       - `workflow_change_watch_lag_seconds`: `COALESCE(max(EXTRACT(EPOCH FROM bounds.now - next_check_at)) FILTER (WHERE status = 'active' AND next_check_at <= bounds.now), 0)`
       - `workflow_change_watchers_auto_paused`: `count(*) FILTER (WHERE status = 'paused' AND consecutive_auth_failures >= 3)`
       - `workflow_webhook_deliveries_dead_letter_last24h`: `count(*) FILTER (WHERE status = 'dead_letter' AND received_at >= bounds.since)`
  2. **`/ui/work` (`AttentionSourceKind` + `attention_sources!`) (`F1`, `F4`):**
     - Add `AttentionSourceKind::TriggerPaused` (`"trigger_paused"`) across ALL 5 surfaces:
       1. `src/domain/entities/attention.rs`: enum variant + `as_str()`/`FromStr` + `cursor_round_trips_every_sort_component` test.
       2. `src/application/attention.rs`: `managed_team_work` (aligning `TriggerPaused` visibility/link rules with `BindingRefusal` — visible in `team_work` for managers of the watcher's desk or company admins for company-wide watchers!).
       3. `src/adapters/persistence/attention.rs`:
          - New `UNION ALL` branch in `attention_sources!` for `workflow_change_watchers WHERE status = 'paused' AND consecutive_auth_failures >= 3` (`team_work`, `priority = 'high'`, `next_action = 'Reconnect credentials and resume change-watcher'`).
          - Extend `BindingRefusal` union in `attention_sources!` to join `workflow_webhook_deliveries` -> `workflow_webhook_triggers` (`workflow_binding_id`) where `status = 'ignored' AND ignore_reason IS NOT NULL AND ignore_reason <> 'filter_not_matched' AND received_at >= params.as_of - interval '7 days'`, AND `workflow_change_watch_polls` -> `workflow_change_watchers` (`workflow_binding_id`) where `outcome = 'refused' AND polled_at >= params.as_of - interval '7 days'` (`F4`).
          - `item_href`: `AttentionSourceKind::TriggerPaused => Some(format!("/ui/triggers?company_id={}&watcher_id={}", item.company_id, item.source_id))`.
          - `attention_page`: strip `item.href` for `AttentionSourceKind::TriggerPaused` when `!query.manager` (matching `BindingRefusal` & `F1`).
       4. `src/adapters/http/pages/attention.rs`: `attention_card` badge label `"Watcher paused"` for `AttentionSourceKind::TriggerPaused`.

## Contract Impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations/disposition | Focused checks |
| --- | --- | --- | --- |
| `src/application/workflow/triggers_admin.rs`, `src/adapters/persistence/workflow/triggers_admin.rs`, `src/infra/workflow/services.rs`, `src/infra/workflow.rs` | `ui_triggers.rs`, `PostgresPersistence`, `WorkflowServices` | Per-unit RBAC scope, zero secret fields in read DTOs, strict read-only op & binding filtering, CHECK-safe toggles, `raw_payload` scrubbing + fail-closed `redact_json`, zero-mutation dry runs | `ui_triggers_authoring_`, `triggers_inspector_and_dry_run_` |
| `src/adapters/workflow_change_watch.rs`, `src/adapters/persistence/workflow/change_watch_fetch.rs` | `PostgresChangeWatchFetcher::fetch_dry_run`, `DryRunWatcherDispatchAuthority`, `FetchReloadMode` | Sandbox wall, read-only op enforcement, lease-free post-DNS HTTP reload, vault custody (`integration-boundary.py`), MCP `close().await`, zero lease/DB mutation | `triggers_inspector_and_dry_run_`, `change_watch_worker_` |
| `src/adapters/http/routes/ui_triggers.rs`, `src/adapters/http/pages/triggers.rs`, `src/adapters/http/pages/schedules.rs`, `src/adapters/http/routes/mod.rs` | `/ui/triggers*`, `/ui/schedules`, `routes::router()` | Per-unit RBAC (`404` for plain members, outsiders, cross-unit managers), CSRF verified via `browser_security`, `no-store` on reveal, zero inline JS (`<script>`/`on*`/`hx-on`), zero `*-bordered`, `"desk"` copy, HTML escaping, `scripts/check-css.sh` | `ui_triggers_authoring_`, `rendered_markup_carries_no_inline_javascript` |
| `src/domain/entities/attention.rs`, `src/application/attention.rs`, `src/adapters/persistence/attention.rs`, `src/adapters/http/pages/attention.rs` | `/ui/work`, `/companies/{id}/attention`, `AttentionCursor` | Auto-paused watchers (`TriggerPaused`) + external trigger refusals in `BindingRefusal` joined via `workflow_binding_id`, manager-only hrefs | `triggers_inspector_and_dry_run_`, `attention_` |
| `src/adapters/webhooks/ingress.rs`, `src/application/workflow/change_watch_worker.rs`, `src/application/workflow/metrics.rs`, `src/adapters/persistence/workflow/metrics.sql`, `src/application/workflow/metrics_tests.rs` | `/metrics`, `MonitoringService`, `WorkflowMetrics` | `webhook_triggers_received_total`, `webhook_signature_failed_total`, `change_watch_polls_total`, 34 `workflow_*` gauges (`workflow_change_watch_lag_seconds`, `workflow_change_watchers_auto_paused`, `workflow_webhook_deliveries_dead_letter_last24h`) | `triggers_inspector_and_dry_run_`, `workflow_metrics_` |

## Acceptance Mapping

| Criterion | Production path and case | Decisive assertion | Actual check/evidence | Status |
| --- | --- | --- | --- | --- |
| AC1: Trigger authoring UI, secret custody, CSRF & per-unit RBAC | `ui_triggers.rs`, `pages/triggers.rs`, `triggers_admin.rs` | Plain members, outsiders, AND cross-unit managers (Desk A manager on Desk B or company-wide trigger) receive `404` across `/ui/triggers*`; cross-origin cookie POST without CSRF fails via `browser_security`; webhook create & rotate return `Cache-Control: no-store` with one-time secret reveal + full `{public_base_url}/hooks/...` URL + dual-secret grace countdown; Blueprint-imported secretless webhook cannot be activated before rotation; subsequent `GET` renders NEVER include persisted secret or envelope; hostile `<script>` payloads (`concat!("<script>", ...)`) are HTML-escaped; every UI link targets a routed path in `TRIGGER_UI_PATHS`; zero inline JS (`rendered_markup_carries_no_inline_javascript`) or v4 `*-bordered` classes | `logs/ET-P04-B1-R1-verify.txt` (`rendered_markup_carries_no_inline_javascript` 1/1, `schedule_pages_only_target_routed_paths` 1/1, `ui_triggers_authoring_` 2/2) + B independent `desk_wording` 8/8 & `list_escapes_source_text_and_links` 1/1 | PASS (`ET-P04-B1-R1-N1`) |
| AC2: Live inspector & zero-mutation dry runs | `ui_triggers.rs`, `triggers_admin.rs`, `workflow_change_watch.rs`, `change_watch_fetch.rs` | Inspector renders last 50 deliveries (`raw_payload` scrubbed/redacted) & polls with run links; webhook dry run loads binding via `binding_rows::read_binding_at` and validates via `bundle.compiled().validate_input` with 0 DB writes; watcher dry run fetches live read-only response (even for `paused` watcher, honoring post-DNS reload, sandbox wall, and vault custody) & computes exact diff preview while leaving `watch_seen_items`, `workflow_change_watch_polls`, `workflow_change_watchers`, and `workflow_runs` completely untouched; skipped-item reset and pause/resume toggles work cleanly | `logs/ET-P04-B1-R1-verify.txt` (`triggers_inspector_and_dry_run_` 1/1, `change_watch_worker_` 5/5) | PASS (`ET-P04-B1-R1-N1`) |
| AC3: Operational metrics & `/ui/work` visibility | `ingress.rs`, `change_watch_worker.rs`, `metrics.rs`, `metrics.sql`, `attention.rs` | `MonitoringService` records `webhook_triggers_received_total`, `webhook_signature_failed_total`, `change_watch_polls_total{outcome}`, and `WorkflowMetrics` exposes all 34 `workflow_*` gauges including `workflow_change_watch_lag_seconds` and `workflow_change_watchers_auto_paused`; auto-paused watchers (`consecutive_auth_failures >= 3`) and repeated external trigger refusals appear in `/ui/work` `team_work` for managers with `/ui/triggers` links (stripped for non-managers) | `logs/ET-P04-B1-R1-verify.txt` (`triggers_inspector_and_dry_run_` 1/1, `workflow_metrics_` 3/3, `cursor_round_trips_every_sort_component` 1/1) + B independent `department_workspace_attention_count_query_plan` 1/1 & `attention_groups_a_bindings_refusals_into_one_team_work_row` 1/1 | PASS (`ET-P04-B1-R1-N1`) |
| AC4: Repo hygiene, CSS & boundary checks | `cargo fmt --check`, `git diff --check`, `clippy -D warnings`, `integration-boundary.py`, `check-integration-docs.py`, `scripts/check-css.sh`, `sqlx prepare --check`, `source_modules` | Zero warnings, zero boundary violations, `.sqlx/` matches migrated schema, all rendered CSS classes exist in `assets/app.css` | `logs/ET-P04-B1-R1-verify.txt` (`PASS`; `scripts/check-css.sh` & `scripts/transport-boundary-check.sh` `NOT EXERCISED` on host due to missing `tailwindcss`/`rg`, Python CSS audit 153/153 `PASS`) | PASS (`ET-P04-B1-R1-N1`; partial host tools disclosed) |

## Check Results
- **Architecture Gate `ET-P04-G1-R1`:** `REVISE` (`ET-P04-G1-R1-N1`, defects `F1`–`F4`, suggestions `S1`–`S4`; all addressed in `ET-P04-D1`..`D4` rev 2).
- **Architecture Gate `ET-P04-G1-R2`:** `PASS` (`ET-P04-G1-R2-N1`, baseline digest `f2705930101b661d49a9fddefb72f467aae073d03b1b5772493308eb54d606bc`).
- **Batch `ET-P04-B1-R1`:** **`PASS`** (`ET-P04-B1-R1-N1`, frozen digest `63a4fee075353cb013c13f3c5388fc1510bddab60637c05b96c62e7257f0ed4c`, 0 blocking defects, 3 optional Phase 05 polish suggestions `S1`–`S3`). Evidence manifest `logs/ET-P04-B1-R1.evidence.json` (`PASS: 3`, `NOT EXERCISED: 2` for `scripts/check-css.sh` [no `tailwindcss`] and `scripts/transport-boundary-check.sh` [no `rg`]). Log `logs/ET-P04-B1-R1-verify.txt` (`sha256: 4861a842e2563a1add738899443c14051ae43a8d9941190831054b690d27a1f6`). Phase 04 Reviewer B killed at phase acceptance.
