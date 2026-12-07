# Phase p03 Task: Microsoft Teams Adapter

- **Phase:** `p03` (`plan/03-workplace-messaging/03-microsoft-teams-adapter.md`)
- **Author:** Conversation `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (`gemini-4-neon-high`)
- **Coordination:** Revision 3 (`plan/03-workplace-messaging/phases/p03/docs/logs/coordination-rev3.md`)
- **Acknowledged notices:** `WM-PWI-001 / r1`, `WM-PWI-002 / r1`, `WM-PWI-003 / r1`, `WM-PWI-004 / r1`, `03WM-C001 / r1`, `03WM-C002 / r1`
- **Architecture gate:** Not required (no schema or shared contract changes; builds directly on `p01` Chat Transport Kit and `p02` transport-neutral seams).

## Scope & Batches

### Batch `WM-P03-B1` (03A + 03B cohesive batch)
- **03A — Entra / Bot Framework installation & bindings:**
  - `src/adapters/protocols/teams/{mod,config,jwt,client,oauth}.rs`
  - `src/adapters/http/routes/teams_oauth.rs`
  - Tenant-pinned M365 installation (`external_tenant_key = tenant_id`, non-secret `metadata = { app_id, service_url, bot_name }`, encrypted `OauthClientSecret` in `integration_credentials`), strict `serviceUrl` host allowlist (`*.botframework.com` / `*.teams.microsoft.com` HTTPS only; rejects HTTP, IP literals, userinfo, query/fragment, and arbitrary/internal domains), clean disconnect, explicit manager-consent channel bindings (`StandardChannel`/`PrivateChannel`/`DirectMessage`), and verified `aadObjectId` identity linking with active company membership enforced FIRST.
- **03B — Bot Framework ingress, Adaptive Cards v1.5 egress & wiring:**
  - `src/adapters/protocols/teams/{cards,ingress,egress}.rs`
  - `src/adapters/http/routes/webhooks/teams.rs`
  - `TeamsWebhookVerifier` on `WebhookAdmissionGuard` verifying RS256 Bot Framework bearer JWT against cached OpenID metadata + JWKS (`iss`, `aud`, `exp`, `nbf`, signature) BEFORE JSON parsing or DB lookup, validating `serviceUrl` against strict allowlist, verifying `channelData.tenant.id` against pinned installation, and admitting `message` + `invoke` (`adaptiveCard/action`) activities into `InboundEventInbox`.
  - `TeamsInboundDecoder`: strips `<at>Name</at>` -> `@slug`, maps `conversation.id` + reply-chain -> `ExternalThreadKey` and `activity.id` -> `ExternalMessageKey`, uses immutable `from.aadObjectId` as `QualifiedIdentity` subject (never falling back to display name or email), routes bound channels via `preflight_binding_inbound` (preserving `ChannelAccessMode::Members` non-override), 1:1 DMs, and `adaptiveCard/action` invokes to `InteractiveCallback`.
  - `TeamsBotConnectorClient` single-flight per-installation OAuth token cache + `TeamsRenderer` + `TeamsEgressClient` (`ChatDeliveryEngine`): chunked markdown (`ChatChunkPolicy::MICROSOFT_TEAMS`), Adaptive Cards v1.5 (`Action.Execute`), `PUT` in-place card refresh after settlement, `429 Retry-After`, and `outcome_unknown` reconciliation.
  - Wired into `src/adapters/protocols/mod.rs`, `src/adapters/http/{app_state,routes/mod,routes/webhooks/mod}.rs`, `src/infra/setup{,.rs,/mail.rs,/inbound.rs}`.

## Focused Verification Plan
1. Fresh disposable PostgreSQL DB: `cargo sqlx migrate run`, `cargo fmt --check`, `git diff --check`, `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`, `SQLX_OFFLINE=true cargo check --all-targets`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked --test source_modules`.
2. Focused tests (`src/adapters/persistence/workflow/teams_adapter_tests.rs`, wired via `#[path = "teams_adapter_tests.rs"]` in `admission_tests.rs`):
   `cargo test --locked --lib -- teams_installation_ teams_ingress_ teams_egress_ teams_adaptive_card_ dependency_tests`
   covering tenant pinning, `serviceUrl` allowlist refusal, cross-company isolation, non-member identity-link rejection, spoofed `iss`/`aud`/`tenant_id` & pre-parse invalid JWT rejection, `<at>` mention stripping + `aadObjectId` + members-only desk non-override, Adaptive Card `Action.Execute` decision settlement + `PUT` refresh + unlinked/second-click rejection, concurrent single-flight OAuth token refresh (8 concurrent deliveries -> 1 token request), `429 Retry-After`, and `outcome_unknown` reconciliation.
