# 04 — WhatsApp Business Adapter

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Deliver **WhatsApp Business (Meta Cloud API)** support on the Step 01 Chat Transport Kit so
customer-facing SMBs, field teams, and executives can run workflows, send documents/images, and
approve actions over WhatsApp while strictly respecting Meta's 24-hour messaging window and
template rules.

Depends on [01 — Chat transport kit and interactive cards](01-chat-transport-kit-and-interactive-cards.md).

## Batch 04A — Meta Cloud API installation, webhook ingress, and media bridging

Implement `src/adapters/protocols/whatsapp/{config,client,ingress,media}.rs` and
`src/adapters/http/routes/webhooks/whatsapp.rs`:

- **Installation & phone-number binding:** Company admin configures a Meta WhatsApp Business
  Account (`waba_id`, `phone_number_id`, encrypted permanent system-user access token, encrypted
  app secret, verify token) in `transport_installations`, binding each `phone_number_id` to a
  company Desk (either internal allowlisted phone numbers or `@public` customer support desk with
  Stage-1 heuristic spam/rate guards).
- **Webhook verification & ingress via `WebhookAdmissionGuard`:**
  - Handles `GET` webhook hub challenge (`hub.verify_token` constant-time check).
  - Verifies `POST` `X-Hub-Signature-256` HMAC-SHA256 against the installation's app secret before
    storing in `InboundEventInbox`.
  - Deduplicates Meta webhook redeliveries by `(binding_id, wamid)`.
- **Normalization (`WhatsAppInboundDecoder`):**
  - Maps normalized E.164 `wa_id` to `QualifiedIdentity` (`WhatsApp`, `installation_id`, `wa_id`).
  - Maps 1:1 customer threads by `(binding_id, wa_id)` (preserving `context.id` reply references
    for correlation) and updates `last_inbound_customer_message_at` on the external thread record.
  - Supports interactive button/list reply payloads (`type = "interactive"`) mapped directly into
    `InteractiveCallback` for `InteractiveCallbackRouter`.
  - **Media bridging:** Downloads inbound PDFs/images/documents through `guarded_http` with strict
    size/MIME caps, hashes bytes, and stores them via existing `ObjectStore`
    (`src/adapters/storage/mod.rs`) as canonical message attachments (identical to email attachment
    handling).

**Focused checks:** `whatsapp_ingress_` database-backed tests covering HMAC signature rejection,
duplicate `wamid` idempotency, media size-cap refusal, and `last_inbound_customer_message_at`
tracking.

## Batch 04B — 24-hour customer-care window guard, template egress, and status receipts

Implement `src/adapters/protocols/whatsapp/{egress,window}.rs`:

- **24-hour session window policy (`CustomerCareWindowGuard`):**
  - Meta rejects free-form WhatsApp messages sent more than 24 hours after the user's last inbound
    message. Before calling the Cloud API, `WhatsAppEgressClient` checks
    `last_inbound_customer_message_at`:
    - Within 24h: sends free-form chunked text or **Interactive Reply Buttons** (up to 3 buttons,
      e.g., `Approve` / `Reject` / `Open in App`) for `InteractivePrompt`s.
    - Outside 24h: sends only an explicitly configured, company-approved **Meta Message Template**
      mapped on the binding (e.g., `approval_needed` or `case_update`), or fails deterministically
      with `DeliveryFailureKind::WindowExpiredTemplateRequired` (no futile retries) and surfaces an
      actionable item in `/ui/deliveries`.
- **Delivery status webhook reconciliation:**
  - Processes Meta `statuses` callbacks (`sent`, `delivered`, `read`, `failed`) to update
    `message_deliveries` telemetry and resolve any `outcome_unknown` parts by `wamid`.

**Focused checks:** `whatsapp_egress_` database-backed tests:
- Inside 24h window sends free-form text and interactive approval buttons.
- Outside 24h window with no template fails fast with `WindowExpiredTemplateRequired` (zero HTTP
  calls); with an approved template sends the template payload.
- Status callback transitions delivery state and reconciles `outcome_unknown` cleanly.
