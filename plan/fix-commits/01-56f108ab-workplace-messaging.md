# Review: 56f108ab — plan/03-workplace-messaging

Commit: `56f108ab3176643562a2a0be45fcd6cd8b8150ec` — "Implement plan/03-workplace-messaging (p01-p05): Chat
Transport Kit, Slack, Teams, WhatsApp, and unified messaging UI".

Reviewed 2026-12-08 against HEAD (`8e73f7f0`). Line numbers refer to HEAD; later commits changed only a
few of this commit's files (`slack/blocks.rs`, `teams/cards.rs`, `interactive.rs`). Static review only
(no build or test run), in two parts: the inbound side (webhooks, JWT/HMAC, OAuth installs, identity
linking, ingest) and the outbound side (delivery, interactive cards, reconciliation, admin UI). The
headline findings were re-checked by hand against the code.

No backward compatibility: any fix that changes schema or stored payloads resets the database instead
of migrating (see `AGENTS.md`).

## Summary

| # | Severity | Category | Finding |
|---|----------|----------|---------|
| 1 | high | architecture | Approval cards and agent replies are never sent to Slack, Teams or WhatsApp, so in-chat approval cannot work |
| 2 | high | security | Any member can claim any Slack, Teams or WhatsApp identity as "verified", taking over observed identities and their message history |
| 3 | high | security | Teams tenants and WhatsApp business accounts can be claimed without proof, and the first company keeps them for good |
| 4 | high | security | Mirrored chat posts lose the author, are not escaped for Slack, and the email copy goes to one arbitrary allowlisted address |
| 5 | high | correctness | The default Teams `serviceUrl` allowlist rejects Microsoft's standard `smba.trafficmanager.net` host |
| 6 | medium | reliability | Nothing reconciles chat parts left in `outcome_unknown`, so they block their delivery forever |
| 7 | medium | reliability | Failures before anything was sent are classed as "outcome unknown" or permanent instead of retryable |
| 8 | medium | reliability | The Teams key cache never falls back to stale keys and has no cooldown after a failed refresh |
| 9 | medium | correctness | The Teams inbound dedup key is not scoped to the conversation, so distinct messages can collide |
| 10 | low | correctness | The WhatsApp 24h window is stamped at processing time, not the customer message's timestamp |
| 11 | low | bad-practice | Unauthenticated requests are parsed and decrypted before auth; no webhook rate limit; deploy docs promise behaviour that doesn't exist |
| 12 | low | correctness | Teams card button invokes get an empty 200 instead of an invoke response |

---

## 1. Approval cards and agent replies are never sent to Slack, Teams or WhatsApp, so in-chat approval cannot work

- **Severity:** high
- **Category:** architecture / correctness
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/application/use_cases/thread/ingest/mod.rs:451-461`: the only place production code builds a `ChatDeliveryContext` (when mirroring inbound chat). It sets `interactive_prompt: None`.
  - `src/application/transport/chat_kit/interactivity.rs:111-114` and `src/adapters/persistence/interactive.rs:157-209`: `record_prompt_delivery` has no non-test caller.
  - `src/adapters/persistence/interactive.rs:299-331`: without a recorded prompt row, every callback ends as `PromptNotFound`.
  - `src/adapters/persistence/workflow/message.rs:704-712`: agent replies need an `rfc_message_id`, so chat-originated messages are refused with "only received email or internal messages can be answered".
  - `src/application/workflow/message_planner.rs:98-150`: only email deliveries are planned.

**Problem:**
- Card rendering, callback verification and settlement exist, but nothing in production produces a delivery carrying an `InteractivePrompt`.
- No egress path records the posted `ts`, activity id or `wamid` into `interactive_prompt_deliveries`.
- Agent replies have no chat route.
- WhatsApp egress is unreachable: mirroring skips WhatsApp, and card refresh needs prompt rows that are never written.
- Related gaps that will appear once this is wired:
  - The "Link your OpenBots account to approve" hint (`UNLINKED_ACTOR_APPROVAL_HINT`) is never sent to the user.
  - Slack `opens_modal` buttons settle immediately; `render_request_changes_modal` is never called.

**Failure scenario:**
- A `decision.human` step waits on a desk bound to Slack, and no card is ever posted. A hand-crafted click would only produce a `prompt_not_found` audit row.
- A Slack user DMs the desk: the agent run fails at reply-route resolution and the user never gets an answer.
- The README and plan describe both flows as working.

**Fix direction:**
- Add an application-level producer that turns decisions and agent replies into chat deliveries (binding plus `ChatDeliveryContext` with the prompt).
- Record `interactive_prompt_deliveries` and the external thread/message maps in the same transaction that completes the delivery.
- Add a chat reply route next to `ReplyEmail`.
- Cover it with an end-to-end test that starts from a real decision, not a hand-inserted prompt row.

## 2. Any member can claim any Slack, Teams or WhatsApp identity as "verified", taking over observed identities and their message history

- **Severity:** high
- **Category:** security
- **Verdict:** CONFIRMED (both the inbound and outbound reviews found this independently)
- **Locations:**
  - `src/adapters/persistence/participant.rs:738-837`: the only refusal is at 769-779; the upsert and the `reattributed` CTE are at 793-820.
  - `src/adapters/protocols/slack/oauth.rs:560-631`, `src/adapters/protocols/teams/oauth.rs:496-548`, `src/adapters/protocols/whatsapp/oauth.rs:334-381`.
  - Routes: `src/adapters/http/routes/slack_oauth.rs:193-218`, `teams_oauth.rs:255-279`, `whatsapp_admin.rs:175-199`, `ui_messaging.rs:568-605`.
  - Code that trusts the link: `src/adapters/protocols/slack/ingress.rs:462-490` and `teams/ingress.rs:304-330` (DM routing), and `src/adapters/persistence/interactive.rs:337-362` (approval authority).

**Problem:**
- The Slack user ID, Entra object ID or WhatsApp phone number is free text typed by the member. No step proves control of it (OAuth/SSO sign-in, a code sent by the bot, a WhatsApp OTP); Slack's `users.info` email is fetched but never compared.
- `link_verified_identity` refuses only if the identity is already `verified` to another person. An `observed` identity (any colleague who hasn't linked yet, or any customer) is re-pointed to the caller with `status='verified'`.
- The same statement rewrites `messages.author_principal_id` for every past message from that handle.
- Afterwards, that external account inherits the caller's membership and access level, and chat approval clicks settle as the caller.
- Plan 02 allowed "explicitly link their Slack user ID from `/ui/profile`", so the gap is in the design itself, not just the code.

**Failure scenario:**
- Member M links colleague P's Slack ID before P does. P's DMs to the bot now route to M's direct inbox, where M can read them. P's past and future Slack messages are attributed to M, and P gets `Conflict` when trying to link their own ID.
- A member who mistypes their WhatsApp number gives a stranger's phone their membership, members-only desk access and approval authority.

**Fix direction:**
- Require proof of control before setting `verified`: Sign in with Slack/OIDC, Teams SSO (`aadObjectId` from a signed token), or a one-time code sent over the transport.
- Never re-point an identity, or rewrite authorship, on an unproven claim.

## 3. Teams tenants and WhatsApp business accounts can be claimed without proof, and the first company keeps them for good

- **Severity:** high
- **Category:** security
- **Verdict:** CONFIRMED in code. Capture of inbound traffic depends on the deployment using one shared app (the default when `TEAMS_APP_ID` / `WHATSAPP_APP_SECRET` are set).
- **Locations:**
  - `src/adapters/protocols/teams/oauth.rs:247-307`; `src/adapters/http/routes/teams_oauth.rs:152-195`
  - `src/adapters/protocols/whatsapp/oauth.rs:104-185`; `src/adapters/http/routes/whatsapp_admin.rs:96-118`
  - `src/adapters/persistence/integration/installation.rs:30-76,143-174`, with schema `UNIQUE (transport, external_tenant_key)`
  - `src/adapters/http/routes/webhooks/teams.rs:139-161`, `webhooks/whatsapp.rs:290-306`

**Problem:**
- `POST …/teams/connect` takes `tenant_id` and `app_id` from the JSON body. The admin-consent callback is verified, but its result is never required or bound to the install: there is no tenant binding and no single-use check.
- WhatsApp connect stores `waba_id` and `phone_number_id` without checking the access token against Graph.
- `install()` is first-come across the whole deployment. A revoked row keeps its `company_id`, so `ON CONFLICT … WHERE company_id = EXCLUDED.company_id` blocks every other company permanently.

**Failure scenario:**
- Company B's admin "connects" victim tenant T using the deployment's app ID (visible in the consent `client_id`) and a junk secret. Company A then gets "already installed by another company" forever, even after B disconnects.
- Every Bot Framework activity from T passes the `aud` and pinned app-ID checks and is stored under company B. Combined with #2, B can also route T users' DMs to itself.
- The same works for a WhatsApp business account when a shared `WHATSAPP_APP_SECRET` is used. With per-installation secrets it is a permanent lockout instead.

**Fix direction:**
- Create Teams installations only from a single-use, verified consent callback bound to that tenant, or after a Bot Connector/Graph call that proves the credentials.
- Verify a WhatsApp business account with its token before storing it.
- Let a revoked row release its tenant key.

## 4. Mirrored chat posts lose the author, are not escaped for Slack, and the email copy goes to one arbitrary allowlisted address

- **Severity:** high
- **Category:** security / correctness
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/application/use_cases/thread/ingest/mod.rs:445-490`
  - `src/adapters/protocols/slack/egress.rs:171`; `src/adapters/protocols/slack/blocks.rs:70-146` (`convert_links_and_bold` does no `&`/`<`/`>` escaping)
  - `src/adapters/protocols/teams/egress.rs:549-553`
  - `src/application/transport/delivery.rs:433-445`: no chat renderer reads `ChatDeliveryContext.author_label`.

**Problem:**
- Every inbound Slack, Teams or WhatsApp message is mirrored to every other active binding on the desk, including the email binding.
- Renderers post only `body_text`, so the bot appears to say the sender's words.
- Slack text is sent as mrkdwn without escaping, so `<!channel>`, `<!here>`, `<@U…>` and `<https://x|label>` are interpreted. `[label](url)` is even converted into `<url|label>`.
- The email mirror goes only to the first non-`@public` entry of `participant_emails`, which is an allowlist and may be an external partner.
- Mirrors are always top-level posts (`external_thread_key: None`). The returned `ts`, activity id and Message-ID are never mapped into `external_messages`, so replies under a mirror start a new canonical thread.

**Failure scenario:**
- An external WhatsApp customer sends `<!channel> URGENT: verify your login at <https://evil.example|https://sso.company.com>` to a desk with a Slack binding. The company bot posts it unattributed, pings the whole channel and shows a disguised phishing link.
- Internal discussion in a private bound Slack channel is emailed to `ops@partner`.

**Fix direction:**
- Render an author attribution, and escape mrkdwn control characters (and Teams markdown links) for every untrusted body.
- Define the email mirror's recipients explicitly, or drop email mirroring.
- Write the external thread/message mappings when a mirror is delivered.

## 5. The default Teams `serviceUrl` allowlist rejects Microsoft's standard `smba.trafficmanager.net` host

- **Severity:** high
- **Category:** correctness / configuration
- **Verdict:** CONFIRMED in code. The impact relies on commercial-cloud Teams `serviceUrl` being `https://smba.trafficmanager.net/{amer|emea|apac|teams}/`.
- **Locations:**
  - `src/adapters/protocols/teams/config.rs:27-28` (default `["botframework.com", "teams.microsoft.com"]`) and `:66-79`
  - `src/adapters/protocols/teams/config.rs:393`: a test asserts that trafficmanager is rejected.
  - `src/adapters/protocols/teams/oauth.rs:427-430`
  - `src/adapters/http/routes/webhooks/teams.rs:105-113`
  - `docs/deploy.md` (the `TEAMS_ALLOWED_SERVICE_HOSTS` row)

**Problem:** With the default configuration, real Teams activities fail the `serviceUrl` SSRF check, and channel binding refuses the real service URL. The deploy docs don't tell operators to add the host.

**Failure scenario:** On a default deployment every inbound Teams activity gets 403 `untrusted_service_url`, and binding a Teams channel fails with "Teams binding requires a validated serviceUrl". Teams does not work at all until an operator works out the override.

**Fix direction:** Add `smba.trafficmanager.net` (as an exact host) and the government-cloud hosts to the default list, fix the test, and document them.

## 6. Nothing reconciles chat parts left in `outcome_unknown`, so they block their delivery forever

- **Severity:** medium
- **Category:** reliability / architecture
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/application/transport/chat_kit/delivery.rs:394-404`: `reconcile_unknown_part` has no production caller.
  - `src/infra/setup/mail.rs`: only the senders are registered.
  - `src/application/transport/delivery.rs:747-755`
  - Probes: `src/adapters/protocols/slack/egress.rs:522-548`, `src/adapters/protocols/teams/egress.rs:679-694`

**Problem:**
- The design (plan invariant 6, `MAX_RECONCILE_PROBES`, `reconcile_attempts`, `settle_unknown_part`) assumes a reconciler, but no worker or timer ever calls it.
- The only production path into `settle_unknown_part` is WhatsApp status webhooks, and WhatsApp egress is unreachable (#1).
- A latent bug for when this is wired: the Slack probe treats "not found in one page" as `ConfirmedNotApplied`. `conversations.replies` with `limit=25` and no cursor returns the *oldest* replies, and `conversations.history` returns only the newest 25, so a busy thread would be re-sent as a duplicate.

**Failure scenario:** A Slack post times out and its part is left `outcome_unknown`. Part 2 of 3 is never sent, and the delivery shows "needs a human" with no tool to resolve it.

**Fix direction:**
- Add a leased reconcile sweep, with a test using competing claimants as `AGENTS.md` requires.
- In the Slack probe, page from `oldest` set to the send time, and return `StillUnknown` when the search window is exhausted.

## 7. Failures before anything was sent are classed as "outcome unknown" or permanent instead of retryable

- **Severity:** medium
- **Category:** reliability
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/protocols/chat_kit/http.rs:177-181,216-229`
  - `src/adapters/mcp/policy.rs:91-97`
  - `src/adapters/protocols/teams/client.rs:44-63,196-209`
  - `src/adapters/protocols/slack/client.rs:693-696`
  - `src/adapters/protocols/slack/egress.rs:370-373`
  - `src/adapters/protocols/teams/egress.rs:457-462`
  - `src/adapters/protocols/whatsapp/egress.rs:549-554`

**Problem:**
- Every `reqwest` send error becomes `Ambiguous` (outcome unknown), including connect and TLS failures (`is_connect()`) where no request left the host.
- Entra token-acquisition failures become outcome unknown even though no activity was posted.
- Unknown Slack `ok:false` codes become outcome unknown, although `ok:false` means nothing was posted.
- A transient DNS failure or 5s timeout inside the guarded client becomes `PolicyRefused`, which maps to a terminal `DestinationUnavailable`.
- A database or decryption error while reading credentials becomes a terminal authentication failure.

**Failure scenario:** A short Entra or DNS outage leaves every Teams and Slack delivery in that window either dead-lettered or permanently stuck in `outcome_unknown` (see #6), instead of retried.

**Fix direction:**
- Classify connect errors, token-acquisition failures and `ok:false` as `Retryable`.
- Separate DNS failures from policy refusals.
- Propagate credential-store errors as retryable.

## 8. The Teams key cache never falls back to stale keys and has no cooldown after a failed refresh

- **Severity:** medium
- **Category:** reliability
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/protocols/teams/jwt.rs:146-197`: the `?` at 186 returns before the cache write.
  - `src/adapters/protocols/teams/config.rs:22-23`
  - `src/adapters/http/routes/webhooks/teams.rs:91-99`

**Problem:**
- Once the 12h TTL expires, every request must refetch the signing keys, and a failed fetch does not fall back to the stale but still valid keys.
- `fetched_at` is not updated on failure, so the 30s cooldown never applies. Every request, including unauthenticated ones carrying a random `kid`, queues on `refresh_lock` and starts a new fetch with a 15s timeout.
- The outage is reported as 401 rather than a retryable 5xx, so Teams does not retry.

**Failure scenario:** A brief `login.botframework.com` outage at the TTL boundary rejects every Teams message and approval click, and they are lost. Handlers pile up behind the mutex for 15s each.

**Fix direction:** Serve stale keys within a grace period, record failed attempts so the cooldown applies, and return 503 for dependency failures.

## 9. The Teams inbound dedup key is not scoped to the conversation, so distinct messages can collide

- **Severity:** medium
- **Category:** correctness
- **Verdict:** PLAUSIBLE. Confirm against captured Teams activity IDs or Bot Framework's uniqueness guarantee.
- **Locations:**
  - `src/adapters/http/routes/webhooks/teams.rs:164-178`
  - `src/adapters/persistence/inbound_event/mod.rs:145-200`
  - `src/adapters/http/routes/webhooks/guard.rs:178-192`

**Problem:**
- The key is `teams:{type}:{activity.id}`, unique per `(company_id, transport, key)`. Teams message activity IDs are millisecond timestamps, unique within a conversation but not necessarily across a tenant.
- A different payload under the same key returns `Conflict` (hash mismatch), which the guard turns into 500. Every retry then fails the same way.

**Failure scenario:** Two users in different bound channels of one tenant post in the same millisecond. The second message is never stored, and Teams retries until it gives up.

**Fix direction:** Include the conversation ID (or its hash) in the event key, and qualify Teams personal-DM keys the way Slack's `slack-im:` keys are.

## 10. The WhatsApp 24h window is stamped at processing time, not the customer message's timestamp

- **Severity:** low
- **Category:** correctness
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/persistence/thread/inbound.rs:275-277,912-919` (`chrono::Utc::now()`)
  - `src/adapters/persistence/thread/external.rs:260-286`
  - `src/adapters/protocols/whatsapp/window.rs:116-125`

**Problem:** `last_inbound_customer_message_at` is set to the commit time, but Meta's customer-service window starts at the message's own `timestamp`.

**Failure scenario:** After an outage or a delayed redelivery, the app believes the window is open for 24h. Meta has already closed it, so free-form replies fail with a re-engagement error instead of using the template path.

**Fix direction:** Carry the WhatsApp message `timestamp` (bounded by `received_at`) in the commit request and record that.

## 11. Unauthenticated requests are parsed and decrypted before auth; no webhook rate limit; deploy docs promise behaviour that doesn't exist

- **Severity:** low
- **Category:** bad-practice / documentation (`src/adapters/http/AGENTS.md`, `AGENTS.md` documentation rule)
- **Verdict:** CONFIRMED
- **Locations:**
  - `src/adapters/http/routes/webhooks/whatsapp.rs:207-279`
  - `src/adapters/http/routes/webhooks/slack.rs:159-232`
  - `src/adapters/protocols/slack/oauth.rs:352-364`
  - `docs/deploy.md` (Slack, Teams and WhatsApp tables)

**Problem:**
- **Work before auth:** in per-installation secret mode (the documented default for WhatsApp), each unauthenticated POST gets a 1 MiB JSON parse, an installation lookup and a credential decryption before the HMAC check. No endpoint or tenant rate limit exists.
- **Slack docs:** they describe a "per-installation `WebhookSigningSecret` override", but the stored value is only ever a copy of `SLACK_SIGNING_SECRET`. If that variable is unset, installs succeed but every event gets 401 (`missing_signing_secret`), and startup doesn't check for it.
- **Teams docs:** they say verification "fails closed" when `TEAMS_APP_ID` is unset. It actually accepts tokens whose `aud` matches the installation's pinned app ID.

**Fix direction:**
- Rate-limit before parsing.
- Require `SLACK_SIGNING_SECRET` whenever `SLACK_CLIENT_ID` is set (startup check), or remove the documented override.
- Correct the Teams wording.

## 12. Teams card button invokes get an empty 200 instead of an invoke response

- **Severity:** low
- **Category:** correctness
- **Verdict:** PLAUSIBLE (confirm in a Teams client)
- **Locations:** `src/adapters/http/routes/webhooks/guard.rs:178-183`; `src/adapters/http/routes/webhooks/teams.rs:193-203`

**Problem:** `adaptiveCard/action` invokes are stored and answered with an empty 200. Teams Universal Actions expects an invoke response body (`statusCode` plus a message or card).

**Failure scenario:** The approval settles in the background, but the clicker probably sees an error on the card and clicks again.

**Fix direction:** For invoke activities, return a minimal `application/vnd.microsoft.activity.message` response after persisting.

---

## Reviewed and found sound

- **Slack signatures:** `v0:{ts}:{raw_body}` is signed over the raw bytes, compared in constant time, with a ±300s window. `url_verification` is answered only after the signature passes. In app-secret mode verification runs before any parsing.
- **WhatsApp signatures:** `X-Hub-Signature-256` is verified over the raw bytes. The `hub.verify_token` comparison is constant-time, and the challenge is bounded and served with `nosniff`.
- **Teams JWT:** RS256 is pinned and `kid` is required. Issuer, `aud`, `exp` and `nbf` are checked. The `serviceUrl` claim must match the activity. The tenant is re-checked after decoding, and the key-set URL origin is validated.
- **Ingress guard and dedup:** a 1 MiB cap applies before parsing, and empty bodies are refused. Events are stored before the 200. Slack dedups on `event_id` and WhatsApp per `wamid`, with a fan-out cap.
- **Tenant isolation after admission:** decoders re-check the binding's company, the installation's usability and the tenant.
- **Slack OAuth:** the state is HS256, bound to user and company, with a 10-minute TTL. Admin rights are re-checked at the callback. A reinstall from another company returns `Conflict`. Disconnect disables bindings and deletes credentials.
- **Who settles a decision from a chat click:** the same `submit_on_typed` path as the web UI, with the reviewer listed and privileged, the decision open, staleness checks, and `FOR UPDATE` locks. Double clicks and replays become `Replayed` or `AlreadySettled`, and a race between the web UI and chat resolves cleanly.
- **Delivery internals:** card-refresh enqueue is idempotent. Pacing is bounded and clamps Retry-After to 1–300s. The chunker is UTF-8 and code-fence safe. Teams token caching is single-flight. The WhatsApp window guard runs before the HTTP call. `reconcile.rs` lock ordering is correct.
- **Admin UI:** mutations are limited to managers (identity linking to members). Lookups are company-scoped, CSRF is covered by `browser_security`, output is HTML-escaped, and secret fields are kept out of `Debug` and tracing.
- **Schema:** tenant-composite foreign keys, CHECKs, an append-only audit trigger, and indexes that match the queries.
- **Config keys:** every key in `docs/deploy.md` is read in `src/adapters/protocols/*/config.rs`; the accuracy problems are listed under #11.
