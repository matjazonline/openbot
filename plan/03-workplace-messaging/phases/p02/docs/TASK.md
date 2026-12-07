# Phase p02 — Slack Adapter and Interactive Approvals

- **Plan source:** `plan/03-workplace-messaging/02-slack-adapter-and-interactive-approvals.md`
- **Coordination revision pinned:** Revision 2 (`plan/03-workplace-messaging/phases/p02/docs/logs/coordination-rev2.md`, carrying `03WM-C001 / r1`)
- **Base accepted phase:** `p01` (`WM-P01-B1-R2` PASS, digest `6febabd83ab2a6d7d09127210352828a7520bd795d5225e96454ca7090ca74ad`)
- **No backward compatibility:** Zero compatibility shims, dual reads/writes, or legacy decoders; schema remains unchanged from `p01`.
- **Architecture Gate:** Not required (`p02` consumes `p01`'s accepted Chat Kit contracts with zero schema changes and no new concurrency protocol).

## Scope (Batch `WM-P02-B1` — 02A + 02B)

### Transport-neutral prerequisites (reusable by `p02`, `p03`, `p04`)
1. `DeliveryContext::Chat(ChatDeliveryContext)` in `src/application/transport/delivery.rs` & `compose.rs` (plus fallible `external_destination()` returning `Option<ExternalDestination>`).
2. `ThreadUseCases::preflight_binding_inbound` in `src/application/use_cases/thread/ingest/{mod,routing}.rs` and `InstalledConversation` authored mention body support in `room_addressing.rs` so bound chat conversations (private channels, desks, rooms) enforce binding access policies without overriding department-derived grants on members-only desks, support reply-before-root thread correlation, and translate mentions identically to email/web.
3. Explicit verified external identity linking and provider-profile-claim recording (`ParticipantIdentityLinker` port in `src/application/ports/participant.rs`, implemented in `src/adapters/persistence/participant.rs`), ensuring Slack profile emails are stored strictly as `provider_profile_claim` and never auto-linked.
4. `SlackAppConfig` in `src/adapters/protocols/slack/config.rs` (optional app OAuth/signing env keys with explicit validation; per-workspace credentials stay encrypted in `integration_credentials`).

### Batch 02A — Slack OAuth installation, identity linking, and channel bindings
- `src/adapters/protocols/slack/{mod,config,client,oauth}.rs`
- `src/adapters/http/routes/slack_oauth.rs`
  - Signed HS256 OAuth v2 CSRF state (`leeway = 0`, <= 600s, bound to `company_id` + `user_id` + `nonce`).
  - OAuth v2 exchange via `SlackApiClient` (`ChatHttpClient` / `guarded_http`), storing encrypted `BotAccessToken` (+ optional `WebhookSigningSecret`) in `integration_credentials`, `external_tenant_key = team_id`, non-secret `metadata = {"bot_user_id": ...}`, and cross-company isolation.
  - Clean disconnect/uninstall disabling bindings (`InstallationRevoked`), revoking/deleting credentials, and revoking installation without deleting canonical threads.
  - Explicit conversation bindings: private non-shared non-archived channels require explicit manager consent (`BindingAccessGrant`); shared/ext_shared/archived/public channels rejected unless company admin explicitly opts a `@public` desk into a public channel.
  - Explicit member Slack user ID linking from `/ui/profile` (or API route), storing profile email strictly as `provider_profile_claim`.

### Batch 02B — Events API, Interactivity webhooks, and Block Kit egress
- `src/adapters/protocols/slack/{blocks,ingress,egress}.rs`
- `src/adapters/http/routes/webhooks/slack.rs`
- Runtime wiring in `src/infra/setup/{mail,inbound,setup}.rs`, `src/adapters/http/{app_state,routes/mod,routes/webhooks/mod}.rs`
  - `SlackWebhookVerifier` via `WebhookAdmissionGuard` verifying `X-Slack-Signature` (`v0=...`) + `X-Slack-Request-Timestamp` (±5 min), handling `url_verification` safely without tenant writes, admitting `/webhooks/slack/events` and `/webhooks/slack/interactions` into `InboundEventInbox`.
  - `SlackInboundDecoder`: closed subtype allowlist, bot self-echo drops (`SelfEcho`), `thread_ts.unwrap_or(ts)` -> `ExternalThreadKey` and `ts` -> `ExternalMessageKey` (reply-before-root), `<@U...>` & `@slug` translation into canonical room/desk addressing, DM routing to linked member's assistant/direct principal or explicitly addressed `@agent_slug`, and `block_actions`/`view_submission` decoding into `InboundEventDecodeOutcome::InteractiveCallback`.
  - `SlackRenderer` + `SlackEgressClient` (`ChatDeliveryEngine`): markdown -> Slack `mrkdwn` chunks (`chunk_markdown_message`), threaded `chat.postMessage`, Block Kit cards for `InteractivePrompt` + `chat.update` for `InteractiveCardRefreshPayload`, and bounded `conversations.replies` reconciliation for `outcome_unknown` via non-secret metadata markers.

## Verification Contract
- Fresh isolated Postgres database (`cargo sqlx migrate run`, `cargo sqlx prepare --check -- --all-targets`, `SQLX_OFFLINE=true cargo check --all-targets`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`).
- Focused tests: `slack_installation_`, `slack_binding_`, `slack_ingress_`, `slack_egress_`, `slack_interactivity_`, `dependency_tests`, `source_modules`.
- Preserved untracked file `output/website-previews/v2-smb-brand-editorial.png` untouched.
