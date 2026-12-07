# Phase p04 Task: WhatsApp Business Adapter

- **Phase:** `p04` (`plan/03-workplace-messaging/04-whatsapp-business-adapter.md`)
- **Author:** Conversation `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (`gemini-4-neon-high`)
- **Coordination:** Revision 4 (`plan/03-workplace-messaging/phases/p04/docs/logs/coordination-rev4.md`)
- **Acknowledged notices:** `WM-PWI-001 / r1`, `WM-PWI-002 / r1`, `WM-PWI-003 / r1`, `WM-PWI-004 / r1`, `03WM-C001 / r1`, `03WM-C002 / r1`
- **Architecture gate:** Not required (zero schema changes; extends transport-neutral `ChatDeliveryReconciler` / `CustomerCareWindowStore` and `ChatHttpClient::download_bytes` cleanly on existing `external_threads.last_inbound_customer_message_at`, `message_deliveries`, and `FileStorage`).

## Scope & Batches

### Batch `WM-P04-B1` (04A + 04B cohesive batch)
- **Shared transport-neutral seams:**
  - `ChatHttpClient::download_bytes(request, max_bytes)` (`src/adapters/protocols/chat_kit/http.rs`) enforcing streaming byte caps over `guarded_http`.
  - `CustomerCareWindowStore` & `DeliveryStatusReceiptStore` (`src/application/transport/chat_kit/delivery.rs`, implemented on `PostgresPersistence` in `src/adapters/persistence/thread/external.rs` & `src/adapters/persistence/delivery/reconcile.rs`), plus atomic `last_inbound_customer_message_at` timestamp update inside `bind_conversations` (`src/adapters/persistence/thread/inbound.rs`) for non-relay inbound messages.
- **04A — Meta Cloud API installation, webhook ingress, and media bridging:**
  - `src/adapters/protocols/whatsapp/{mod,config,client,oauth,media,ingress}.rs`
  - `src/adapters/http/routes/webhooks/whatsapp.rs` (`GET /webhooks/whatsapp` constant-time hub challenge + `POST /webhooks/whatsapp` `X-Hub-Signature-256` HMAC-SHA256 verified BEFORE JSON parsing via `WebhookAdmissionGuard`)
  - `src/adapters/http/routes/whatsapp_admin.rs` (connect/disconnect/bind phone number/profile E.164 identity linking with active company team membership enforced FIRST)
  - `WhatsAppInboundDecoder`: E.164 `wa_id` -> `QualifiedIdentity(WhatsApp, installation_id, wa_id)`, 1:1 thread key `(binding_id, wa_id)` preserving `context.id`, `last_inbound_customer_message_at` tracking, `interactive` button/list reply -> `InteractiveCallback`, media download via `guarded_http` with strict size/MIME caps + SHA-256 + `FileStorage::store_object(BucketKind::Private, ...)`, and `statuses[]` reconciliation (`Ignore(DeliveryConfirmation)`).
- **04B — 24-hour customer-care window guard, template egress, and status receipts:**
  - `src/adapters/protocols/whatsapp/{window,egress}.rs`
  - `CustomerCareWindowGuard`: inside 24h -> free-form chunked text (`ChatChunkPolicy::WHATSAPP`) or Interactive Reply Buttons (up to 3 buttons); outside 24h -> approved Meta Message Template configured on `channel_bindings.metadata["templates"]`, or fail fast with `FailureClass::WindowExpiredTemplateRequired` (zero outbound HTTP calls!).
  - `biz_opaque_callback_data` + `wamid` status receipt reconciliation (`sent`/`delivered`/`read`/`failed`) resolving `outcome_unknown` parts cleanly without duplicates.
  - Wired into `src/adapters/protocols/mod.rs`, `src/adapters/http/{app_state,routes/mod,routes/webhooks/mod}.rs`, `src/infra/setup{,.rs,/mail.rs,/inbound.rs}`.

## Focused Verification Plan
1. Fresh disposable PostgreSQL DB: `cargo sqlx migrate run`, `cargo fmt --check`, `git diff --check`, `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`, `SQLX_OFFLINE=true cargo check --all-targets`, `SQLX_OFFLINE=true cargo clippy --all-targets -- -D warnings`, `cargo test --locked --test source_modules`.
2. Focused tests (`src/adapters/persistence/workflow/whatsapp_adapter_tests.rs`, wired via `#[path = "whatsapp_adapter_tests.rs"]` in `admission_tests.rs`):
   `cargo test --locked --lib -- whatsapp_ingress_ whatsapp_egress_ whatsapp_window_ whatsapp_media_ dependency_tests`
   covering HMAC rejection (including pre-parse malformed body -> 401), GET hub challenge, duplicate `wamid` idempotency, media download + SHA-256 storage + size-cap refusal, `last_inbound_customer_message_at` tracking, inside-24h free-form + interactive approval buttons settling `decision.human`, outside-24h fail-fast `WindowExpiredTemplateRequired` (0 HTTP calls) vs approved template send, and `statuses[]` webhook reconciliation of `outcome_unknown` deliveries.
