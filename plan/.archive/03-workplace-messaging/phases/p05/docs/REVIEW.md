# Phase p05 Review Ledger

| Round | Review Note | Snapshot Digest | Verdict | Reviewer |
| --- | --- | --- | --- | --- |
| `WM-P05-B1-R1` | `WM-P05-B1-R1-N1` | `befdfba65c1b359f05c637fd4f325746e0ab7972a4bdc2e1685011dbce560809` | **CHANGES REQUESTED** | `c9e52517-ba24-4469-be65-35627ddeca10` (`gemini-4-neon-high`, pre-authorized fallback) |
| `WM-P05-B1-R2` | `WM-P05-B1-R2-N1` | `1e4f21485fd9e98b31cb227243bf940c8e1b2e659a7adac7b906f651351298ca` | **PASS** | `c9e52517-ba24-4469-be65-35627ddeca10` (`gemini-4-neon-high`, pre-authorized fallback) |

---

## `WM-P05-B1-R1-N1` — CHANGES REQUESTED

- **Verified Snapshot Digest:** `befdfba65c1b359f05c637fd4f325746e0ab7972a4bdc2e1685011dbce560809` (independently reproduced via `bash /Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4/scripts/snapshot.sh plan/03-workplace-messaging/phases/p05/docs`).
- **Verified Evidence Manifest:** `plan/03-workplace-messaging/phases/p05/docs/logs/WM-P05-B1-R1.evidence.json` validated cleanly (`PASS: 3`, `NOT EXERCISED: 2`, `FAIL: 0`).
- **Verdict:** **CHANGES REQUESTED**

### Positive Verification Highlights
- **Atomic multi-transport mirroring (`05A-1`):** `ThreadUseCases::plan_binding_mirrors` (`src/application/use_cases/thread/ingest/mod.rs:386-561`), `CommitPlan::set_deliveries` (`commit.rs:142-144`), `create_deliveries` binding `stored.id` onto pre-commit mirror deliveries inside the same transaction after `recognise_redelivery` (`src/adapters/persistence/thread/inbound.rs:270-310, 1177-1197`), and `DeliveryComposer::interface` matching exact `binding_id` for `DeliveryContext::Chat` (`src/application/transport/compose.rs:240-257`) enforce binding-ID source exclusion and transactional atomicity cleanly.
- **Cross-transport E2E, adversarial, concurrency, and zero-egress test suites (`05A-1`–`05A-5`):** `src/adapters/persistence/transport/cross_transport_tests.rs` and `src/adapters/http/routes/webhooks/cross_transport_webhook_tests.rs` exercise real PostgreSQL transactions, `DecisionFixture`, real RS256 Teams JWT / Slack HMAC / Meta HMAC pre-parse verification, `413 PAYLOAD_TOO_LARGE`, 4-worker `Barrier`-synchronized inbound & delivery races with `429 Retry-After: 1` per-installation pacing, and dynamic zero-egress TCP-listener verification (`hit_count == 0`). Zero weakened checks or mock-only bypasses.
- **Operator documentation (`05B-2`):** Independently verified a 17-for-17 exact match between every workplace messaging environment variable named in `docs/deploy.md` and `src/adapters/protocols/{slack,teams,whatsapp}/config.rs` (wired via `src/infra/setup.rs`), plus accurate startup validation claims. `docs/transport_architecture.md` and `README.md` are consistent with implemented behavior.
- **Invariants & CSS/CSP hygiene:** Zero protocol leakage into `src/domain/` or `src/application/`; zero raw `reqwest::Client::new()`/`builder()` across all chat protocol adapters and new routes; `output/website-previews/v2-smb-brand-editorial.png` is untouched (`MD5: ace27e36d7681d59140b4fa40164232f`); all 77 Tailwind/daisyUI 5 utility classes in `src/adapters/http/pages/messaging_integrations.rs` exist in `assets/app.css`; zero inline `<script>` tags; XSS escaping and `desk_wording` / inline-JS page guards pass.
- **Retained verification logs (`05B-3`):** Verified `p05-build-checks.txt`, `p05-focused-tests.txt` (`source_modules` 8/8 + 44/44 focused tests), `p05-stack-budget.txt` (42/42 at 2048 KiB), and `p05-full-suite.txt` (5,800 passed; 2 page-guard findings fixed and re-verified PASS; 8 `cloudroom-plugin` tests and `rg`/Tailwind/Playwright/Docker gates honestly marked `NOT EXERCISED` with local prerequisite reasons).

---

### Blocking Findings

#### `WM-P05-B1-R1-F1` [High] — `GET /ui/integrations/messaging` exposes company-wide private desk bindings, external endpoint IDs, and manager-only delivery diagnostics to non-manager members (and renders `"Unknown desk"` for every binding)
- **Location:**
  - `src/adapters/http/routes/ui_messaging.rs:568-595`
  - `src/adapters/http/pages/messaging_integrations.rs:64-138, 142-225, 334-386`
  - `src/adapters/http/routes/ui_messaging_tests.rs:228-241`
- **Failure scenario:**
  - When a non-manager company member (`can_manage == false`) requests `GET /ui/integrations/messaging`:
    1. `ui_messaging.rs:569-572` unconditionally calls `ws.channel_bindings.list_bindings_for_company(company.id)`, loading **every** binding across the company — including private `Members`-only desks that the member has no viewer grant to see.
    2. `ui_messaging.rs:573-579` leaves `channels = Vec::new()` when `!can_manage`.
    3. `messaging_integrations.rs:357-385` then renders the entire company's desk-bindings table to the non-manager member, disclosing every private desk's `external_endpoint_key` (Slack channel ID, Teams conversation ID, WhatsApp `phone_number_id`) and `display_label`, while displaying `"Unknown desk"` in the `Desk` column for every single row because `channels` is empty.
    4. `ui_messaging.rs:580` and `messaging_integrations.rs:74, 114-120, 212` also query and expose company-wide `message_deliveries` counts and link to `/ui/deliveries?company_id={company_id}`, which is a manager-only workspace (`load_managed_company`) that returns 404/denied to regular members.
  - `ui_messaging_tests.rs:228-241` only checks that `Link Your Chat Identity` is present and `/disconnect` is absent, missing both the private-binding disclosure and `"Unknown desk"` defect.
- **Minimal fix:**
  - Gate the manager-only sections (`Health & Rate-Limit Diagnostics`, `/ui/deliveries` links, `Connected Provider Installations` management/revoked list, and `Desk Bindings & Explicit Access Grants`) strictly on `can_manage`, and skip querying `list_bindings_for_company` and `load_diagnostics` when `!can_manage`.
  - For non-manager company members (`!can_manage`), render only the company switcher (when applicable) and the `Link Your Chat Identity` panel (populated solely with active installations' IDs, display names, and transports).
  - Add DB-backed assertions in `ui_messaging_tests.rs` verifying that a regular member's rendered page omits private desk bindings, `external_endpoint_key`s, binding `display_label`s, `"Unknown desk"`, and `/ui/deliveries` links.

#### `WM-P05-B1-R1-F2` [Medium] — `Start Slack OAuth install` and `Start Microsoft Teams admin consent` links in `/ui/integrations/messaging` point directly at JSON API endpoints instead of redirecting the browser
- **Location:**
  - `src/adapters/http/pages/messaging_integrations.rs:296-299`
  - `src/adapters/http/routes/ui_messaging.rs:74-91`
  - (Compare `src/adapters/http/routes/slack_oauth.rs:95-112` and `src/adapters/http/routes/teams_oauth.rs:130-150`)
- **Failure scenario:**
  - `messaging_integrations.rs:297-298` renders anchor links directly to `/api/companies/{company_id}/integrations/slack/install` and `/api/companies/{company_id}/integrations/teams/install`.
  - Both routes are JSON APIs returning `200 OK` with `application/json` (`{"authorize_url": "...", "state": "..."}` and `{"admin_consent_url": "...", "state": "..."}`), not HTTP redirects. Clicking either button from `/ui/integrations/messaging` dumps raw JSON (or a raw JSON error payload when env is unconfigured) into the browser tab instead of starting the Slack OAuth / Microsoft Entra admin-consent redirect flow.
- **Minimal fix:**
  - Add manager-gated UI install-start routes in `ui_messaging.rs` (e.g., `POST /ui/integrations/messaging/slack/install` and `POST /ui/integrations/messaging/teams/install`, keeping `browser_security` same-origin CSRF protection) that invoke `slack_service.begin_install(...)` / `teams_service.begin_admin_consent(...)` and return `Redirect::to(&url)` (`303 See Other`) on success, or re-render `/ui/integrations/messaging` with a styled `400` error alert via `safe_feedback` when deployment env vars are unconfigured.
  - Wire the Slack/Teams install actions in `messaging_integrations.rs` to those UI routes and cover both the redirect response (when configured) and clean UI error rendering (when unconfigured) in `ui_messaging_tests.rs`.

#### `WM-P05-B1-R1-F3` [Medium] — Teams binding creation via `/ui/integrations/messaging/bindings` unconditionally overwrites the installation's regional `service_url` with `https://smba.botframework.com/` when the optional form input is left blank
- **Location:**
  - `src/adapters/http/routes/ui_messaging.rs:415-441`
  - (Compare `src/adapters/protocols/teams/oauth.rs:415-426`)
- **Failure scenario:**
  - `TeamsInstallationService::bind_conversation` (`src/adapters/protocols/teams/oauth.rs:415-426`) accepts `service_url: Option<String>` and falls back to `installation.metadata["service_url"]` when `None` so regional Microsoft Teams tenants (e.g., `https://smba.botframework.com/emea`, `https://smba.botframework.com/amer`, `https://smba.botframework.com/apac`) retain their tenant-pinned Bot Connector endpoint.
  - `ui_messaging.rs:416-422` replaces a blank `service_url` input with `.unwrap_or("https://smba.botframework.com/")` and passes `Some(service_url)`, silently clobbering the installation's stored regional `service_url` and breaking outbound Bot Connector delivery for regional tenants.
- **Minimal fix:**
  - Pass `service_url: form.service_url.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(ToOwned::to_owned)` into `TeamsBindingRequest` so blank inputs inherit `installation.metadata["service_url"]` while explicit overrides still pass through `validate_service_url`.
  - Add a DB-backed test in `ui_messaging_tests.rs` binding a Teams conversation with `service_url: None` against an installation with a regional `service_url` (e.g., `https://smba.botframework.com/emea`) and asserting the persisted binding metadata retains `https://smba.botframework.com/emea`.

#### `WM-P05-B1-R1-F4` [Medium] — `ui_messaging_tests.rs` omits router-level CSRF (`browser_security`) proof and negative authorization tests for non-manager / cross-tenant POST mutations
- **Location:**
  - `src/adapters/http/routes/ui_messaging_tests.rs`
- **Failure scenario:**
  - `ui_messaging_tests.rs` invokes handler functions directly and never exercises `ui_messaging::router()` behind `crate::adapters::http::security::browser_security` to prove cross-origin cookie `POST`s are rejected with `403 FORBIDDEN`.
  - It also omits negative DB-backed assertions verifying:
    1. A non-manager (`fixture.member`) is rejected (`NotFound`) on `POST /ui/integrations/messaging/whatsapp/connect` and `POST /ui/integrations/messaging/bindings` with zero persisted rows.
    2. A stranger / cross-company caller is rejected (`NotFound`) on `POST /ui/integrations/messaging/identities/link`, `/bindings`, `/whatsapp/connect`, and `/disconnect` targeting another company's `company_id`, `installation_id`, or `channel_id`.
    3. Attempting to bind a `Room` (`channel.is_room()`) or link an identity against a `Revoked` installation is cleanly refused.
- **Minimal fix:**
  - Add a router-level test in `ui_messaging_tests.rs` mounting `ui_messaging::router()` with `browser_security` middleware and asserting `403 FORBIDDEN` for cross-origin cookie `POST`s across every `/ui/integrations/messaging/*` write route (following `every_runs_write_refuses_a_cross_origin_cookie_post`), plus DB-backed negative tests covering non-manager `connect_whatsapp`/`create_binding`, cross-company POST attempts, room binding refusal, and revoked-installation identity-link refusal.

---

### Non-Blocking Suggestions
- **`S1` (`src/adapters/http/routes/ui_messaging.rs:394-397, 631`):** Compute `target_is_public_desk` directly from `channel.kind == ChannelKind::Desk && channel.access_mode == ChannelAccessMode::Public` (matching `slack_oauth.rs:170-171`) rather than scanning `participant_emails` for `"@public"`, and use `ws.slack_config.oauth_configured()` for `slack_configured`.
- **`S2` (`src/adapters/http/pages/messaging_integrations.rs:393, 420-429`):** Gate the desk-binding form on `channels.iter().any(|c| !c.is_room())` (not just `!channels.is_empty()`), preventing an empty required `<select name="channel_id">` when a company only has Rooms.
- **`S3` (`src/application/use_cases/thread/ingest/mod.rs:370-376`):** Consider passing `plan.envelope().content` into `plan_binding_mirrors` rather than raw `&draft.content` so any quoted-history stripping stays consistent between canonical messages and mirrored payloads.

---

## `WM-P05-B1-R2-N1` — PASS

- **Verified Snapshot Digest:** `1e4f21485fd9e98b31cb227243bf940c8e1b2e659a7adac7b906f651351298ca` (independently reproduced via `bash /Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4/scripts/snapshot.sh plan/03-workplace-messaging/phases/p05/docs`).
- **Verified Evidence Manifest:** `plan/03-workplace-messaging/phases/p05/docs/logs/WM-P05-B1-R2.evidence.json` validated cleanly (`PASS: 3`, `NOT EXERCISED: 2`, `FAIL: 0`).
- **Verdict:** **PASS** (**ACCEPTED IN PHASE**)

### Resolution Audit (`WM-P05-B1-R1-F1` – `F4` and `S1` – `S3`)
- **`WM-P05-B1-R1-F1` [High] — RESOLVED:** `src/adapters/http/routes/ui_messaging.rs:647-664` skips `list_bindings_for_company` and `load_diagnostics` when `!can_manage` and filters non-manager `installations` to `InstallationStatus::Active` only; `src/adapters/http/pages/messaging_integrations.rs:64-82, 131-158` gates `/ui/deliveries` header links, `Health & Rate-Limit Diagnostics`, `Connected Provider Installations`, and `Desk Bindings & Explicit Access Grants` strictly on `page.can_manage`. Verified by DB-backed non-manager assertions in `ui_messaging_tests.rs:515-533` confirming absence of `/disconnect`, `/ui/deliveries`, `messaging-diagnostics`, `messaging-bindings`, endpoint IDs, private binding labels, and `"Unknown desk"`.
- **`WM-P05-B1-R1-F2` [Medium] — RESOLVED:** `src/adapters/http/routes/ui_messaging.rs:91-98, 224-275` adds manager-gated `POST /ui/integrations/messaging/slack/install` and `POST /ui/integrations/messaging/teams/install` returning `Redirect::to(&url)` (`303 See Other`) when configured and styled `400 Bad Request` UI alerts via `safe_feedback` when unconfigured; `src/adapters/http/pages/messaging_integrations.rs:318-326` replaces `/api/...` anchors with `<form method="post">` buttons. Verified by `ui_messaging_tests.rs:257-342`.
- **`WM-P05-B1-R1-F3` [Medium] — RESOLVED:** `src/adapters/http/routes/ui_messaging.rs:495-520` passes `service_url: Option<String>` (`None` when blank/whitespace) into `TeamsBindingRequest`, allowing `TeamsInstallationService::bind_conversation` to inherit regional `installation.metadata["service_url"]`. Verified by DB-backed EMEA regional `service_url` test in `ui_messaging_tests.rs:453-510`.
- **`WM-P05-B1-R1-F4` [Medium] — RESOLVED:** `src/adapters/http/routes/ui_messaging.rs:78-86` centralizes all 6 POST routes in `WRITE_ROUTES` (1:1 match with `router()`); `ui_messaging_tests.rs:122-157` exercises all 6 routes behind `browser_security` proving `403 FORBIDDEN` on cross-origin cookie `POST`s and `204 NO_CONTENT` on same-origin `POST`s; `ui_messaging_tests.rs:227-267, 407-429, 534-595, 635-651` adds DB-backed negative tests for stranger/non-manager POST mutations, room binding refusal, and revoked-installation identity-link refusal.
- **`S1`–`S3` — ALL RESOLVED:** `ChannelKind::Desk && ChannelAccessMode::Public` and `ws.slack_config.oauth_configured()` (`ui_messaging.rs:476-477, 715`), `has_desks` gating (`messaging_integrations.rs:420-421`), and `CommitPlan::content()` passed to `plan_binding_mirrors` (`commit.rs:142-144`, `ingest/mod.rs:372, 390, 537`).

### Invariants & Retained R2 Evidence Confirmation
- **CSS / CSP / Invariants:** Independently verified 77/77 Tailwind classes in `messaging_integrations.rs` exist in `assets/app.css`, zero inline `<script>`, zero protocol leakage in `src/domain/` or `src/application/`, zero raw `reqwest::Client::new()`/`builder()` in chat adapters or new routes, and `output/website-previews/v2-smb-brand-editorial.png` untouched (`MD5: ace27e36d7681d59140b4fa40164232f`).
- **Retained R2 logs verified:** `logs/p05-r2-build-checks.txt` (`fmt --check`, `git diff --check`, `check-integration-docs.py`, `integration-boundary.py`, `workflow-sample-boundary.py`, `sqlx prepare --check`, offline `cargo check --all-targets`, `clippy --all-targets -- -D warnings` PASS), `logs/p05-r2-focused-tests.txt` (`source_modules` 8/8 + focused/UI/CSRF/page-guards/dependency_tests 23/23 + p01–p04 adapter & daisyUI sweep 26/26 = 57/57 PASS), and `logs/p05-r2-stack-budget.txt` (22/22 PASS at 2048 KiB). Local environment exclusions (`rg`, `node_modules`/`tailwindcss`/`zod`, Playwright, Docker) remain explicitly and accurately recorded as `NOT EXERCISED`.
- **Outcome:** **PASS — ACCEPTED IN PHASE.**
