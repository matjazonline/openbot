# 03 — Microsoft Teams Adapter

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Deliver native **Microsoft Teams** messaging and **Adaptive Card** approvals as a thin peer
adapter on the Step 01 Chat Transport Kit, targeting Microsoft 365 enterprises.

Depends on [01 — Chat transport kit and interactive cards](01-chat-transport-kit-and-interactive-cards.md).

## Batch 03A — Entra / Bot Framework installation and conversation bindings

Implement `src/adapters/protocols/teams/{config,client,jwt,oauth}.rs` and
`src/adapters/http/routes/teams_oauth.rs`:

- **Installation & tenant pinning:** Company admin connects their Microsoft 365 tenant via Entra ID
  admin consent / Azure Bot registration (`tenant_id`, `app_id`, encrypted client secret or
  certificate credential in `transport_installations`). Every inbound activity's `channelData.tenant.id`
  MUST match the pinned `tenant_id` for that company installation.
- **Proactive conversation references:** Store encrypted/validated Teams `serviceUrl` (restricted
  strictly to allowlisted `*.botframework.com` / `*.teams.microsoft.com` HTTPS hosts—never blind
  SSRF to arbitrary URLs) and conversation/channel IDs on `channel_bindings` and
  `external_threads` so scheduled workflows and proactive escalations can message bound Teams
  channels or linked user DMs.
- **Explicit bindings:** Bind private/standard Teams channels to Desks or Rooms with recorded
  manager consent; support 1:1 personal bot DMs for linked company members.

**Focused checks:** `teams_installation_` tests verifying tenant pinning, `serviceUrl` host
allowlist enforcement (rejecting internal/arbitrary URLs), and cross-company isolation.

## Batch 03B — Bot Framework activity ingress and Adaptive Card egress

Implement `src/adapters/protocols/teams/{ingress,egress,cards}.rs` and
`src/adapters/http/routes/webhooks/teams.rs`:

- **Ingress via `WebhookAdmissionGuard`:**
  - Verifies Bot Framework bearer JWT against cached Microsoft OpenID metadata + JWKS keys
    (validating `iss`, `aud` == app ID, `exp`, `nbf`, and signature) before admitting to
    `InboundEventInbox`.
  - Handles both `message` activities and Adaptive Card `invoke` (`adaptiveCard/action`) callbacks
    through the same durable inbox.
- **Normalization (`TeamsInboundDecoder`):**
  - Strips Teams `<at>BotName</at>` mention tags cleanly into canonical `@slug` mentions; extracts
    `conversation.id` + reply-chain ID into `ExternalThreadKey` and `activity.id` into
    `ExternalMessageKey`.
  - Resolves `from.aadObjectId` as the immutable `QualifiedIdentity` subject (never falling back
    to mutable display name or email claims).
- **Egress via `ChatDeliveryEngine`:**
  - Acquires and caches per-installation Bot Framework OAuth tokens with single-flight refresh.
  - Posts chunked markdown replies and **Adaptive Cards v1.5** (`Action.Execute` buttons for
    `decision.human` approvals) via Teams Bot Connector API, and updates cards in place via `PUT`
    activity update after settlement.
  - Handles `429 Too Many Requests` (`Retry-After`) and `outcome_unknown` reconciliation via the
    shared `ChatDeliveryEngine`.

**Focused checks:** `teams_ingress_`, `teams_egress_`, and `teams_adaptive_card_` database-backed
tests with a local JWKS + Bot Connector test double:
- Spoofed `iss`/`aud`/`tenant_id` or untrusted `serviceUrl` rejected before persistence.
- Adaptive Card `Action.Execute` settles `decision.human` for a linked reviewer and refreshes the
  card; unlinked AAD user is denied.
- Single-flight token refresh under concurrent deliveries does not stampede the token endpoint.
