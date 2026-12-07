# Phase p04 Review Ledger

| Round | Review Note | Snapshot Digest | Verdict | Reviewer |
| --- | --- | --- | --- | --- |
| `WM-P04-B1-R1` | `WM-P04-B1-R1-N1` | `b8955af756b4aec05e1f29b2b4f5abb6f9867d9cdaa7ff9504d029ea3b561dcb` | **CHANGES REQUESTED** | `78f7eb4e-0bd0-4290-bc72-fdd071cbc0ee` (`gemini-4-neon-high`, pre-authorized fallback) |
| `WM-P04-B1-R2` | `WM-P04-B1-R2-N1` | `df33e6c150fd32f56260fe47496a061be6ca267f8c45f066522d9447a92d83b5` | **PASS** | `78f7eb4e-0bd0-4290-bc72-fdd071cbc0ee` (`gemini-4-neon-high`, pre-authorized fallback) |

---

## `WM-P04-B1-R1-N1` — CHANGES REQUESTED

- **Verified Snapshot Digest:** `b8955af756b4aec05e1f29b2b4f5abb6f9867d9cdaa7ff9504d029ea3b561dcb` (independently reproduced via `bash /Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4/scripts/snapshot.sh plan/03-workplace-messaging/phases/p04/docs`).
- **Verified Evidence Manifest:** `plan/03-workplace-messaging/phases/p04/docs/logs/WM-P04-B1-R1.evidence.json` validated cleanly (`PASS: 2`, `NOT EXERCISED: 1`, `FAIL: 0`).
- **Verdict:** **CHANGES REQUESTED**

### Positive Verification Highlights
- **Zero raw `reqwest::Client::new()`:** Verified across all WhatsApp files (`src/adapters/protocols/whatsapp/`, `src/adapters/http/routes/webhooks/whatsapp.rs`, `src/adapters/http/routes/whatsapp_admin.rs`); every Graph API and media download call flows through `ChatHttpClient` (`guarded_http`).
- **Pre-parse HMAC & constant-time hub challenge:** `GET /webhooks/whatsapp` verifies `hub.verify_token` with SHA-256 + `subtle::ConstantTimeEq` and replies `text/plain; charset=utf-8` without mutating tenant state; `POST /webhooks/whatsapp` verifies `X-Hub-Signature-256` before JSON parsing or DB queries when deployment `WHATSAPP_APP_SECRET` is configured, and maps pre-HMAC parse/WABA/installation failures to `401` when falling back to per-installation `WebhookSigningSecret`.
- **Membership-first identity linking, cross-company WABA isolation, and numeric ID validation:** `/ui/profile/identities/whatsapp` and `link_member_whatsapp_identity` enforce active company team membership FIRST; `validate_whatsapp_numeric_id` blocks Graph API path/query injection on `waba_id`, `phone_number_id`, and `media_id`; `QualifiedIdentity(WhatsApp, installation_id, +<e164>)` is consistent across ingress, identity linking, thread keys, and egress.
- **24-hour window guard placement:** `WhatsAppEgressClient::send_part` evaluates `CustomerCareWindowGuard` before decrypting `BotAccessToken` or issuing any Cloud API HTTP call, failing fast with `FailureClass::WindowExpiredTemplateRequired` (0 HTTP calls) when outside 24h without an approved template.
- **Strict layering & preserved untracked work:** Zero WhatsApp/Meta Graph protocol leakage into `src/domain/` or `src/application/`; `output/website-previews/v2-smb-brand-editorial.png` is untouched.

---

### Blocking Findings

#### `WM-P04-B1-R1-F1` [High] — Batched Meta WhatsApp webhooks (`entry[]`, `changes[]`, `messages[]`, `statuses[]`, and mixed `messages[]` + `statuses[]`) silently drop events and collide on deduplication keys
- **Location:**
  - `src/adapters/http/routes/webhooks/whatsapp.rs:213-290`
  - `src/adapters/protocols/whatsapp/ingress.rs:412-472`
- **Failure scenario:**
  - Meta Cloud API routinely batches multiple `entry[]`, `changes[]`, `messages[]`, and `statuses[]` items (including mixed `messages[]` and `statuses[]`) into a single signed `POST /webhooks/whatsapp` request.
  - Currently both webhook admission and inbound decoding hardcode index `0` (`/entry/0`, `/entry/0/changes/0/value`, `/messages/0/id`, `/statuses/0/id`, `messages.first()`):
    1. **Dropped `messages[1..]`:** `webhooks/whatsapp.rs:270-275` keys the event solely on `messages[0].id`, and `ingress.rs:461-469` only decodes `arr.first()`, silently dropping every subsequent message in the batch.
    2. **Dropped `messages[]` when `statuses[]` co-occur:** `ingress.rs:453-459` returns early after `handle_statuses` whenever `statuses` is non-empty, silently dropping all `messages[]` in the same `value` (even though admission keyed the row on `messages[0].id`).
    3. **Dropped `statuses[1..]` via key collision:** `webhooks/whatsapp.rs:276-286` keys solely on `statuses[0]`. If Meta sends `[statusA, statusB]` where `statusA` was already received in an earlier delivery, `InboundEventInbox` deduplicates the entire POST on `statusA`'s key and silently drops `statusB`.
    4. **Dropped `changes[1..]` and `entry[1..]`:** Every entry and change after index `0` is silently ignored.
- **Minimal fix:**
  - After verifying `X-Hub-Signature-256` against the raw POST body (once against deployment `WHATSAPP_APP_SECRET`, or per unique `entry.id` against each active installation's `WebhookSigningSecret` when deployment secret is unset, failing closed with `401` on any pre-HMAC error), fan out every `(entry, change, message)` and `(entry, change, status)` across all `entry[]` and `changes[]` into individual normalized single-item `AuthenticatedInboundEvent` records (e.g., via `VerifiedWebhookEvent::AdmitBatch(Vec<AuthenticatedInboundEvent>)` in `WebhookAdmissionGuard` persisting every item before returning `200 OK`).
  - Keep deterministic per-item deduplication keys: `wa:{phone_number_id}:msg:{wamid}` for each message and `wa:{phone_number_id}:status:{wamid}:{status}` for each status so overlapping redeliveries deduplicate only already-seen items without dropping new items in the batch.
  - Add DB-backed regression tests in `whatsapp_adapter_tests.rs` posting a single signed multi-entry / multi-change / multi-message + status batch (and an overlapping redelivery batch), asserting every message commits, every status reconciles, and only the duplicate `wamid` is deduplicated.

#### `WM-P04-B1-R1-F2` [High] — `last_inbound_customer_message_at` is updated on non-external commits (`InboundOrigin::Application` and `InboundAuthor::AgentNotice`), falsely opening Meta's 24-hour customer-care window
- **Location:** `src/adapters/persistence/thread/inbound.rs:275-281`, `src/adapters/persistence/thread/inbound.rs:916-925`
- **Failure scenario:**
  - `commit_as_on` computes `record_customer_window` as `!matches!(author, InboundAuthor::Relay(_))`.
  - That condition evaluates to `true` for non-customer internal commits: both `InboundOrigin::Application` (`IngressOrigin::TrustedApplication`, which uses `InboundAuthor::Observed`) and `InboundAuthor::AgentNotice` (`inbound_notice.rs:50`).
  - Any internal application-originated message or system notice committed against a thread mapped in `external_threads` updates `last_inbound_customer_message_at = Utc::now()`, falsely opening or extending Meta's 24-hour customer-care window. `CustomerCareWindowGuard` will then permit a free-form `POST /messages` outside Meta's real 24h window instead of selecting an approved template or failing fast with `WindowExpiredTemplateRequired`.
- **Minimal fix:**
  - Restrict `record_customer_window` strictly to genuine external inbound messages:
    ```rust
    matches!(author, InboundAuthor::Observed)
        && matches!(request.origin, crate::transport::InboundOrigin::External)
    ```
  - Add a DB-backed regression test proving an `InboundOrigin::Application` (or internal relay) commit does not populate or advance `external_threads.last_inbound_customer_message_at`, while an `InboundOrigin::External` customer message does.

#### `WM-P04-B1-R1-F3` [Medium] — `apply_provider_status_receipt` can violate `octet_length(last_error_detail) <= 512` on multi-byte UTF-8 errors and bypasses workflow-owned delivery exclusion on non-`outcome_unknown` parts
- **Location:**
  - `src/adapters/persistence/delivery/reconcile.rs:473-525`
  - `migrations/20260817000000_init_schema.sql:4176` (`message_delivery_parts_error_check`)
- **Failure scenario:**
  1. **UTF-8 byte-length `CHECK` violation:** Line 494 bounds `failure_detail` by Unicode scalar count (`detail.chars().take(480).collect()`), which can produce up to 1,920 UTF-8 bytes and fail `CHECK (octet_length(last_error_detail) <= 512)`, causing PostgreSQL constraint failures and infinite retry loops in `handle_statuses`.
  2. **Workflow-owned delivery exclusion & locking gap:** While `settle_unknown_part` (`reconcile.rs:54-81`) locks `message_deliveries` `FOR UPDATE` and refuses workflow-owned deliveries (`public.workflow_delivery_origin(company_id, id) IS NOT NULL`), lines 488–524 run unlocked `UPDATE message_delivery_parts` without checking `workflow_delivery_origin`. A status webhook for a workflow-owned delivery can mutate `message_delivery_parts` outside the workflow evidence protocol, and reading `p.status` outside a transaction races with `DeliveryWorker::complete_part`.
- **Minimal fix:**
  - Sanitize and truncate `failure_detail` by UTF-8 byte length (`<= MAX_FAILURE_DETAIL_BYTES`, e.g., via `FailureDetail::parse` or char-boundary byte truncation) before binding `$5`.
  - In `apply_provider_status_receipt`, run the non-`outcome_unknown` update inside a transaction locking `message_deliveries` `FOR UPDATE` (parent before part) and check `public.workflow_delivery_origin(company_id, delivery_id)` first, refusing/skipping mutation for workflow-owned deliveries (`StatusReceiptOutcome::Reconciled(ChatReconcileSettlement::WorkflowOwnedRequiresEvidence)`).
  - Add a focused DB-backed test covering a >512-byte multi-byte UTF-8 `statuses[].errors[0].title` and verifying workflow-owned delivery parts are not mutated by status receipts.

#### `WM-P04-B1-R1-F4` [Medium] — Media bridging retries permanent SSRF/invalid-media rejections, rejects parameterized `application/octet-stream`, and leaves streaming `BodyTooLarge` and post-preflight media skip untested
- **Location:**
  - `src/adapters/protocols/whatsapp/media.rs:78-116`
  - `src/adapters/protocols/whatsapp/ingress.rs:293-326`
  - `src/adapters/persistence/workflow/whatsapp_adapter_tests.rs:150, 224-257, 363-662`
- **Failure scenario:**
  1. **Retry loops on permanent SSRF / policy / invalid-ID rejections:** When `get_media_metadata` rejects a non-numeric `media_id` (`WhatsAppApiError::InvalidParameter`) or `download_media_bytes` refuses a disallowed/SSRF `meta.url` (`WhatsAppApiError::InvalidParameter` or `ChatHttpError::PolicyRefused`), `media.rs:81,105` maps the error to `WhatsAppMediaError::DownloadFailed`, which `ingress.rs:322-324` maps to `InboundEventDecodeOutcome::Retry` instead of a terminal failure.
  2. **Parameterized `application/octet-stream` rejection:** `media.rs:112` compares `!resp_ct.eq_ignore_ascii_case("application/octet-stream")` without stripping `;...` parameters (unlike `is_allowed_whatsapp_mime`), falsely rejecting CDN responses such as `application/octet-stream; charset=binary`.
  3. **Untested streaming cap & post-preflight skip:** In `whatsapp_adapter_tests.rs:237`, `mock_media_metadata` reports `"file_size": 4096` (> `1024`), so `90002` fails at the metadata check (`media.rs:93`) and never executes `ChatHttpClient::download_bytes` / `ChatHttpError::BodyTooLarge`. Furthermore, `mock.media_download_calls` is tracked (line 246) but never asserted, and no test verifies that an unauthorized/rejected message carrying media makes zero media download requests.
- **Minimal fix:**
  - Add a terminal `WhatsAppMediaError::InvalidMedia(String)` variant for `WhatsAppApiError::InvalidParameter(_)` and `WhatsAppApiError::Http(ChatHttpError::PolicyRefused { .. })`, mapping it to `terminal_invalid` in `ingress.rs`.
  - Normalize `resp_ct` by stripping `;...` parameters before checking `DEFAULT_CONTENT_TYPE` in `media.rs:111-116`.
  - Add DB-backed assertions in `whatsapp_adapter_tests.rs` covering: (a) streaming `BodyTooLarge` when metadata omits or under-reports `file_size`; (b) terminal rejection when `meta.url` points to a non-allowlisted host; and (c) `media_download_calls == 0` when an unauthorized sender sends media to a `Members`-only desk.

---

### Non-Blocking Suggestions
- **`S1` (`src/adapters/protocols/whatsapp/window.rs:120-124`):** `elapsed >= Duration::zero()` treats tiny negative clock skew (e.g., millisecond NTP adjustment or multi-node drift between inbound and delivery workers) as an expired 24-hour window (`WindowExpiredTemplateRequired`). Allowing a small bounded skew margin (e.g., `elapsed >= -Duration::seconds(300) && elapsed < Duration::seconds(CUSTOMER_CARE_WINDOW_SECS)`) prevents false expirations on immediate replies while still rejecting far-future timestamps.
- **`S2` (`src/adapters/http/routes/webhooks/whatsapp.rs:131-136`):** Add `(header::X_CONTENT_TYPE_OPTIONS, "nosniff")` alongside `Content-Type: text/plain; charset=utf-8` on the `GET /webhooks/whatsapp` hub challenge response as defense-in-depth against MIME sniffing.
- **`S3` (`src/adapters/protocols/whatsapp/client.rs:194-205`):** Collapse consecutive whitespace in `send_template`'s `clipped_param` and fall back to a short non-empty placeholder when trimmed is empty, since Meta Cloud API rejects template text parameters that are empty or contain more than 4 consecutive spaces.
- **`S4` (`src/adapters/persistence/workflow/whatsapp_adapter_tests.rs`):** Expand R2 test coverage to also assert: (a) per-installation `WebhookSigningSecret` verification (`config.app_secret = None`, including fail-closed `401` on malformed JSON / unknown WABA) and per-installation `GET /webhooks/whatsapp?waba_id=...` verify-token lookup; (b) unlinked actor, unauthorized actor, and second/duplicate interactive button click on WhatsApp approval buttons.

---

### Evidence & Test Quality Assessment
- **Build/lint/migration gate (`logs/p04-build-checks.txt`):** Verified fresh-DB migration (`open_bots_p04_verify`), `cargo fmt --check`, `git diff --check`, `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`, offline `cargo check --all-targets`, `SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings`, and `source_modules` (8/8 PASS).
- **Focused suite (`logs/p04-focused-tests.txt`):** 11/11 PASS (`dependency_tests` 6/6, unit tests 3/3, DB-backed `whatsapp_adapter_tests` 2/2). Existing assertions exercise real Postgres, `DecisionFixture`, local axum Cloud API mocks, HMAC rejection, 24h window transitions, template sends, interactive decision settlement, and single-status `outcome_unknown` reconciliation.
- **`scripts/transport-boundary-check.sh`:** Honestly reported `NOT EXERCISED` (`rg` absent on host PATH); independently verified zero WhatsApp/Meta Graph protocol leakage in `src/domain/` and `src/application/` via `git grep` alongside passing Rust `dependency_tests`.
- **Missing test coverage required for R2:** Add focused DB-backed tests for `F1` (multi-entry / multi-change / multi-message + mixed status webhook batching and overlapping redelivery dedup), `F2` (`InboundOrigin::Application` / non-external commit must not touch `last_inbound_customer_message_at`), `F3` (>512-byte multi-byte UTF-8 status failure detail + workflow-owned delivery exclusion on status receipts), and `F4` (streaming `BodyTooLarge` with omitted/under-reported `file_size`, unallowlisted media URL terminal refusal, and `media_download_calls == 0` on rejected `Members`-only desk ingress), plus `S4` (per-installation secret/verify-token fallback and unlinked/unauthorized/duplicate interactive clicks).

---

## `WM-P04-B1-R2-N1` — PASS

- **Verified Snapshot Digest:** `df33e6c150fd32f56260fe47496a061be6ca267f8c45f066522d9447a92d83b5` (independently reproduced via `bash /Users/mac02/.gemini/config/skills/implement-neon-reviewed-2-4/scripts/snapshot.sh plan/03-workplace-messaging/phases/p04/docs`).
- **Verified Evidence Manifest:** `plan/03-workplace-messaging/phases/p04/docs/logs/WM-P04-B1-R2.evidence.json` validated cleanly (`PASS: 2`, `NOT EXERCISED: 1`, `FAIL: 0`).
- **Verdict:** **PASS** (**ACCEPTED IN PHASE**)

### Resolution Audit (`WM-P04-B1-R1-F1` – `F4` and `S1` – `S4`)
- **`WM-P04-B1-R1-F1` [High] — RESOLVED:** `src/adapters/http/routes/webhooks/guard.rs:39-42, 195-222` adds `VerifiedWebhookEvent::AdmitBatch(Vec<AuthenticatedInboundEvent>)` persisting every item before returning `200 OK`; `src/adapters/http/routes/webhooks/whatsapp.rs:217-460` iterates all `entry[]` -> `changes[]` -> `messages[]` and `statuses[]` (bounded by `MAX_WHATSAPP_BATCH_ITEMS = 256`), refuses cross-WABA batches in per-installation HMAC mode (`401`), and emits normalized single-item events with deterministic per-item dedup keys (`wa:{phone_number_id}:msg:{wamid}` and `wa:{phone_number_id}:status:{wamid}:{status}`). Verified by DB-backed multi-change/multi-message+status batch and overlapping redelivery tests (`whatsapp_adapter_tests.rs:724-891`).
- **`WM-P04-B1-R1-F2` [High] — RESOLVED:** `src/adapters/persistence/thread/inbound.rs:275-277` now gates `record_customer_window` strictly on `matches!(author, InboundAuthor::Observed) && matches!(request.origin, crate::transport::InboundOrigin::External)`. Verified by DB-backed `InboundOrigin::Application` test proving `last_inbound_customer_message_at` stays `None` (`whatsapp_adapter_tests.rs:903-945`).
- **`WM-P04-B1-R1-F3` [Medium] — RESOLVED:** `src/adapters/persistence/delivery/reconcile.rs:418-576` wraps `apply_provider_status_receipt` in a transaction locking `FOR UPDATE OF d, p` (parent before part), enforces `public.workflow_delivery_origin($1, $2)` exclusion before both `OutcomeUnknown` reconciliation and already-settled telemetry updates, and bounds `failure_detail` by UTF-8 byte length via `truncate_utf8_bytes(..., MAX_FAILURE_DETAIL_BYTES)` (`<= 512` bytes on a valid char boundary). Verified by DB-backed 300-emoji (1,200-byte) status receipt test asserting `err_detail.len() == 512` (`whatsapp_adapter_tests.rs:1705-1755`).
- **`WM-P04-B1-R1-F4` [Medium] — RESOLVED:** `src/adapters/protocols/whatsapp/media.rs:41-51, 111-118, 153-167` adds `WhatsAppMediaError::Rejected` for permanent `InvalidParameter`/`PolicyRefused`/4xx refusals (mapped to `terminal_invalid` -> `dead_letter` in `ingress.rs:322-326`) and strips `;...` MIME parameters before checking `DEFAULT_CONTENT_TYPE`. Verified by DB-backed tests exercising parameterized `application/octet-stream; charset=binary`, omitted-`file_size` streaming `BodyTooLarge`, SSRF metadata URL `dead_letter`, `Members`-only private desk preflight media skip, and exact `media_download_calls == 2` assertion (`whatsapp_adapter_tests.rs:404-427, 678-721, 955-974`).
- **`S1`–`S4` — ALL RESOLVED:** `-300s` bounded negative clock-skew tolerance added to `CustomerCareWindowGuard::evaluate` (`window.rs:16, 124`), `X-Content-Type-Options: nosniff` added and asserted on `GET /webhooks/whatsapp` (`webhooks/whatsapp.rs:136`, `whatsapp_adapter_tests.rs:538-544, 566-572`), whitespace collapse + empty guard added to `send_template` (`client.rs:195-204`), and DB-backed tests added for per-installation `?waba_id=` verify-token challenge, per-installation `WebhookSigningSecret` fallback, and unlinked / settled / duplicate WhatsApp interactive button clicks (`whatsapp_adapter_tests.rs:552-572, 822-833, 1421-1566`).

### Invariants & Evidence Confirmation
- **Zero raw `reqwest::Client::new()`** across all WhatsApp files; **zero Meta/WhatsApp protocol leakage** into `src/domain/` or `src/application/`; `output/website-previews/v2-smb-brand-editorial.png` untouched.
- **Retained R2 logs verified:** `logs/p04-r2-build-checks.txt` (fresh-DB `open_bots_p04r2_verify` migration, `cargo fmt --check`, `git diff --check`, `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`, offline `cargo check --locked --all-targets`, `cargo clippy --locked --all-targets -- -D warnings`) and `logs/p04-r2-focused-tests.txt` (`source_modules` 8/8 PASS + focused `whatsapp_`, `dependency_tests`, `chat_kit::`, `webhooks::` 28/28 PASS).
- **Outcome:** **PASS — ACCEPTED IN PHASE.**
