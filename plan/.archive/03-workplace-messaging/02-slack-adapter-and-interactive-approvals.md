# 02 — Slack Adapter and Interactive Approvals

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Deliver production Slack workspace integration built on the Step 01 Chat Transport Kit (fulfilling
and extending steps 12–18 of [plan/.archive/slack-integration](../slack-integration/README.md)), including
private channel and DM bindings, room `@mention` routing, and interactive Block Kit approval cards.

Depends on [01 — Chat transport kit and interactive cards](01-chat-transport-kit-and-interactive-cards.md).

## Batch 02A — Slack OAuth installation, identity linking, and channel bindings

Implement `src/adapters/protocols/slack/{config,client,oauth}.rs` and
`src/adapters/http/routes/slack_oauth.rs`:

- **Installation lifecycle:** OAuth v2 install flow with signed CSRF state (reusing
  `src/adapters/integrations/oauth_state.rs`), storing encrypted bot token, signing secret, team
  ID, and bot user ID in `transport_installations`. Support clean disconnect/uninstall that
  disables bindings and revokes tokens without deleting canonical threads.
- **Explicit conversation bindings:**
  - Private channels (`is_private && !is_shared && !is_ext_shared && !is_archived`) bind to a
    company **Desk** or **Room** only after an explicit manager confirmation dialog showing member
    count and disclosure notice.
  - Direct messages to the Slack app resolve to a linked team member's direct assistant channel or
    explicitly addressed agent principal (honoring the organization-plan rule in
    `plan/.archive/slack-integration/README.md`).
  - Public and Slack Connect (`is_ext_shared`) channels stay rejected in v1 unless a company
    admin explicitly opts a `@public` desk into them with spam/ACL controls.
- **Identity linking:** Company members explicitly link their Slack user ID from `/ui/profile` (or
  via a signed link flow); Slack profile emails are stored only as `slack_profile_claim` provenance.

**Focused checks:** `slack_installation_` and `slack_binding_` database-backed tests covering
encrypted token storage, refusal of shared/archived channels, explicit consent recording, and
cross-company isolation of Slack team IDs.

## Batch 02B — Events API, Interactivity webhooks, and Block Kit egress

Implement `src/adapters/protocols/slack/{ingress,egress,blocks}.rs` and
`src/adapters/http/routes/webhooks/slack.rs`:

- **Ingress via `WebhookAdmissionGuard`:**
  - Verifies `X-Slack-Signature` (`v0=...`) + `X-Slack-Request-Timestamp` (±5 min) before parsing.
  - Handles `url_verification` challenge safely without touching tenant state.
  - Persists both Events API payloads (`/webhooks/slack/events`) and Interactivity block-action
    payloads (`/webhooks/slack/interactions`) into `InboundEventInbox` within Slack's 3-second
    acknowledgment budget.
- **Normalization (`SlackInboundDecoder`):**
  - Closed allowlist of subtypes (human messages, thread replies); drops bot self-echoes (`bot_id`
    matching installation) and edits/joins with explicit ignore reasons.
  - Maps `thread_ts.unwrap_or(ts)` -> `ExternalThreadKey` and `ts` -> `ExternalMessageKey`
    (supporting reply-before-root).
  - Translates Slack `<@U...>` mentions and `@slug` text into canonical `RoomAddressing` / desk
    mention targets so Rooms and multi-agent desks behave identically to email/web.
- **Egress via `ChatDeliveryEngine`:**
  - Renders canonical markdown replies into Slack mrkdwn chunks (`chat.postMessage`), threading
    under `thread_ts`.
  - Renders `InteractivePrompt`s as Slack **Block Kit** cards (`Approve`, `Reject`, `Request
    changes` with optional modal note) and updates them via `chat.update` once decided.
  - Reconciles `outcome_unknown` sends via bounded `conversations.replies` lookup using non-secret
    metadata markers.

**Focused checks:** `slack_ingress_`, `slack_egress_`, and `slack_interactivity_` database-backed
tests with a local scripted Slack API mock:
- Invalid signature / stale timestamp rejected before inbox write.
- Reply-before-root and room `@mention` routing admit the expected agent runs.
- Clicking a Block Kit approval button settles `decision.human` and updates the card; a second
  click or unauthorized click is safely rejected.
- Ambiguous timeout enters `outcome_unknown` and reconciles without duplicate posts.
