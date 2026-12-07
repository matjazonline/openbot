# Phase p04 Handoff: WhatsApp Business Adapter

- **Status:** Accepted in phase (`WM-P04-B1-R2-N1` PASS)
- **Coordination:** Revision 4 (`plan/03-workplace-messaging/phases/p04/docs/logs/coordination-rev4.md`)
- **Active batch:** `WM-P04-B1` (Batches 04A + 04B — resolving `WM-P04-B1-R1` findings `F1`–`F4` + suggestions `S1`–`S4`)
- **Frozen review snapshot:** `df33e6c150fd32f56260fe47496a061be6ca267f8c45f066522d9447a92d83b5` (computed via `snapshot.sh plan/03-workplace-messaging/phases/p04/docs`)
- **Evidence bundle:** `plan/03-workplace-messaging/phases/p04/docs/logs/WM-P04-B1-R2.evidence.json`
- **Reviewer model selection:** `agy usage --json` checked at `p04` boundary: `Claude and GPT models` `3p-weekly` = `0%` (resets `2026-12-12T12:10:26Z`), `Gemini Models` `gemini-weekly` = `53%`, `gemini-5h` = `95%` -> pre-authorized fallback `gemini-4-neon-high` (`Model: "inherit"`).

## R2 Changes Resolving WM-P04-B1-R1
- **F1 [High] — Full multi-entry/change/message/status batch fan-out:**
  - Added `VerifiedWebhookEvent::AdmitBatch(Vec<AuthenticatedInboundEvent>)` to `src/adapters/http/routes/webhooks/guard.rs` so webhook verifiers can atomically admit every item in a batched delivery with independent idempotent deduplication.
  - Updated `src/adapters/http/routes/webhooks/whatsapp.rs` to iterate all `entry[]` -> `changes[]` -> `messages[]` AND `statuses[]` (bounded by `MAX_WHATSAPP_BATCH_ITEMS = 256`), normalizing each item into its own single-item `AuthenticatedInboundEvent` with deterministic per-item `external_event_key` (`wa:{phone_number_id}:msg:{wamid}` / `wa:{phone_number_id}:status:{wamid}:{status}`).
- **F2 [High] — Restrict `last_inbound_customer_message_at` to genuine external inbound messages:**
  - Tightened `record_customer_window` in `src/adapters/persistence/thread/inbound.rs` strictly to `matches!(author, InboundAuthor::Observed) && matches!(request.origin, crate::transport::InboundOrigin::External)` (never `InboundOrigin::Application`, `Internal` relay, or `AgentNotice`).
- **F3 [Medium] — Lock order, workflow-owned guard, and UTF-8 byte-bounded truncation in `apply_provider_status_receipt`:**
  - Rewrote `apply_provider_status_receipt` in `src/adapters/persistence/delivery/reconcile.rs` inside a transaction locking `FOR UPDATE OF d, p` (parent before part), checking `public.workflow_delivery_origin($1, $2)` before both `outcome_unknown` settlement and telemetry updates, and truncating `failure_detail` by UTF-8 **byte** length (`truncate_utf8_bytes(..., MAX_FAILURE_DETAIL_BYTES)` <= 512 bytes).
- **F4 [Medium] — Permanent refusal (`dead_letter`) for SSRF/4xx media errors + MIME parameter stripping:**
  - Added `WhatsAppMediaError::Rejected` in `src/adapters/protocols/whatsapp/media.rs` mapped to `terminal_invalid` (`dead_letter`) in `src/adapters/protocols/whatsapp/ingress.rs`, and stripped `;...` parameters from `response_mime` before checking `DEFAULT_CONTENT_TYPE`.
- **S1–S4:**
  - `S1`: Added `-300s` bounded negative clock-skew tolerance in `CustomerCareWindowGuard::evaluate` (`window.rs`).
  - `S2`: Added `(header::X_CONTENT_TYPE_OPTIONS, "nosniff")` on `GET /webhooks/whatsapp` challenge (`webhooks/whatsapp.rs`).
  - `S3`: Collapsed whitespace runs and guarded empty parameter strings (`"-"`) in `send_template` (`client.rs`).
  - `S4`: Expanded `src/adapters/persistence/workflow/whatsapp_adapter_tests.rs` with full DB-backed regression tests covering `F1`–`F4`, `S2`, and `S4` (multi-message + mixed status batch + overlapping redelivery; `InboundOrigin::Application` non-extension of 24h window; 300-emoji 1,200-byte UTF-8 status receipt truncation to exact 512 bytes; streaming `BodyTooLarge` with omitted `file_size`; parameterized `application/octet-stream; charset=binary` download fallback; SSRF URL `dead_letter`; `Members`-only private desk preflight skipping media download; `nosniff` + per-installation `?waba_id=` challenge & `WebhookSigningSecret` fallback; unlinked + settled + duplicate interactive button clicks).

## R2 Verification Summary
- Fresh-DB (`open_bots_p04r2_verify`) migrate + `cargo fmt --check` + `git diff --check` + `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets` + `SQLX_OFFLINE=true cargo check --locked --all-targets` + `SQLX_OFFLINE=true cargo clippy --locked --all-targets -- -D warnings`: **PASS** (`logs/p04-r2-build-checks.txt`).
- `cargo test --locked --test source_modules` (8/8) + focused `whatsapp_`, `dependency_tests`, `chat_kit::`, `webhooks::` (28/28): **PASS** (`logs/p04-r2-focused-tests.txt`).
- `scripts/transport-boundary-check.sh`: **NOT EXERCISED** (`rg` absent on host PATH; covered by `dependency_tests`).

## Summary of Changes
- Shared transport-neutral seams:
  - `ChatHttpClient::download_bytes(request, max_bytes)` + `ChatHttpError::BodyTooLarge` (`src/adapters/protocols/chat_kit/http.rs`) enforcing streaming byte caps before allocation over `guarded_http`.
  - `CustomerCareWindowStore` & `DeliveryStatusReceiptStore` (`src/application/transport/chat_kit/{delivery,mod}.rs`), implemented on `PostgresPersistence` (`src/adapters/persistence/thread/external.rs`, `src/adapters/persistence/delivery/reconcile.rs`), plus atomic `last_inbound_customer_message_at` tracking on non-relay inbound commits in `src/adapters/persistence/thread/inbound.rs`.
- WhatsApp Business adapter (`src/adapters/protocols/whatsapp/`):
  - `config.rs`: `WhatsAppAppConfig::from_env`, E.164 normalization (`normalize_e164_phone`), numeric WABA/phone ID validation (`validate_whatsapp_numeric_id`), strict Meta media host allowlist (`validate_whatsapp_media_url`).
  - `window.rs`: `CustomerCareWindowGuard` enforcing Meta's 24-hour customer-care window and `WhatsAppBindingTemplates` validation/selection.
  - `client.rs`: `WhatsAppCloudClient` built strictly on `ChatHttpClient` (`send_text`, `send_interactive_buttons`, `send_template`, `get_media_metadata`, `download_media_bytes`).
  - `media.rs`: `bridge_inbound_whatsapp_media` enforcing closed MIME allowlist, streaming byte cap, SHA-256 hashing, and private `FileStorage::store_object(BucketKind::Private, ...)` into `AttachmentMetadata`.
  - `oauth.rs`: `WhatsAppInstallationService` (`connect_installation` sealing `BotAccessToken`, `WebhookSigningSecret`, `WebhookVerifyToken`, `disconnect_installation`, `bind_phone_number` with manager consent + approved templates, `link_member_whatsapp_identity` enforcing active company team membership FIRST).
  - `ingress.rs`: `WhatsAppInboundDecoder` normalizing E.164 `wa_id` (`QualifiedIdentity(WhatsApp, installation_id, wa_id)`), 1:1 customer threads with `context.id` reply references, post-preflight media bridging, `interactive` button/list reply -> `InteractiveCallback`, and `statuses[]` reconciliation (`Ignore(DeliveryConfirmation)`).
  - `egress.rs`: `WhatsAppRenderer` (`ChatChunkPolicy::WHATSAPP`) + `WhatsAppEgressClient` enforcing `CustomerCareWindowGuard` before any HTTP call (free-form/buttons inside 24h; approved template or fail-fast `WindowExpiredTemplateRequired` with zero HTTP calls outside 24h; `biz_opaque_callback_data` correlation).
- HTTP routes & wiring:
  - `src/adapters/http/routes/webhooks/whatsapp.rs` (`GET /webhooks/whatsapp` constant-time hub challenge + `POST /webhooks/whatsapp` pre-parse `X-Hub-Signature-256` HMAC-SHA256 via `WebhookAdmissionGuard`).
  - `src/adapters/http/routes/whatsapp_admin.rs` (admin connect/disconnect, team binding, and `/ui/profile/identities/whatsapp`).
  - Wired into `src/adapters/protocols/mod.rs`, `src/adapters/http/{app_state,routes/mod,routes/webhooks/mod}.rs`, `src/infra/setup{,.rs,/mail.rs,/inbound.rs}`.
- Added DB-backed tests in `src/adapters/persistence/workflow/whatsapp_adapter_tests.rs` (wired via `#[path = "whatsapp_adapter_tests.rs"]` in `admission_tests.rs`).

## Verification Summary
- Fresh-DB (`open_bots_p04_verify`) migrate + `cargo fmt --check` + `git diff --check` + `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets` + `SQLX_OFFLINE=true cargo check --all-targets` + `SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings` + `source_modules` (8/8): **PASS** (`logs/p04-build-checks.txt`).
- Focused WhatsApp & boundary tests (`whatsapp_ingress_`, `whatsapp_egress_`, `whatsapp_window_`, `whatsapp_media_`, `dependency_tests`): **11/11 PASS** (`logs/p04-focused-tests.txt`).
- `scripts/transport-boundary-check.sh`: **NOT EXERCISED** (`rg` absent on host PATH; covered by `dependency_tests`).
