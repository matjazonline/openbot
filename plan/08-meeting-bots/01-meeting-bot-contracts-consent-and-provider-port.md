# 01 — Meeting Bot Contracts, Consent, and Provider Port

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Introduce the `MeetingSession` domain state machine for both capture sources (a bot in a remote
call, or an in-person recording), strict meeting-URL & consent validation, the pluggable
**`MeetingBotProvider` port**, durable signed provider status webhook ingestion, and the
**`SpeechToTextProvider` port** that turns in-person audio into a transcript.

Use [decisions D1–D5](README.md#architecture-decisions), `src/application/transport/inbox.rs`,
`src/adapters/guarded_http.rs` and `src/adapters/persistence/credentials/` as starting points.

## Batch 01A — Domain model, URL allowlist, and `meeting_sessions` schema

Add `src/domain/entities/meeting.rs` and extend `migrations/20260817000000_init_schema.sql`:

- **Validated meeting target (`MeetingJoinUrl`):**
  - Parses HTTPS URLs strictly against a closed platform allowlist:
    - `MeetingPlatform::Zoom` (`zoom.us`, `*.zoom.us` `/j/...`)
    - `MeetingPlatform::GoogleMeet` (`meet.google.com/<code-format>`)
    - `MeetingPlatform::MicrosoftTeams` (`teams.microsoft.com`, `teams.live.com`)
  - Strips tracking query params while preserving legitimate meeting passcodes (`pwd`), never
    logging raw passcodes in plaintext logs or audit details.
- **Capture source (`MeetingSource`):**
  - `RemoteBot`: a bot joins a call. Requires a `MeetingJoinUrl`.
  - `InPerson`: the requester records or uploads audio (Batch 02C). Carries no join URL, platform
    or provider session.
- **Explicit monotonic state machine (`MeetingSessionStatus`):**
  - `RemoteBot`: `Scheduled` -> `Dispatching` -> `WaitingRoom` -> `InCall` -> `Transcribing` ->
    `Completed`
  - `InPerson`: `Recording` -> `Transcribing` -> `Completed`
  - Terminal failure/exit states: `DeniedPermission` (`RemoteBot` only), `Cancelled`, `Failed`,
    `Deleted`. Deletion can supersede any state through a separate deletion fence.
  - A session never enters a state that belongs only to the other source's path.
- **Schema (`meeting_sessions` and `company_meeting_settings`):**
  - `company_meeting_settings`: `(company_id, enabled, provider_kind, encrypted_provider_api_key, encrypted_webhook_secret, default_bot_display_name, max_concurrent_meetings, max_meeting_duration_minutes, transcript_retention_days, allow_audio_retention, in_person_enabled)`
  - `meeting_sessions` represents both sources from the first migration. Give each row `id`,
    `company_id`, `requested_by_user_id`, `source` (the discriminator above), `meeting_title`,
    `consent_confirmed_at` and `consent_confirmed_by_user_id`.
  - Scope uses `visibility` (`private_requester` or `channel_shared`), `access_level`, `channel_id`
    and `thread_id`. Lifecycle uses `status`, `generation`, `duration_seconds`, `failure_reason`,
    `deletion_requested_at`, `created_at`, `updated_at` and `terminal_at`.
  - A nullable `manifest_id` points to the winning artifact set from 03A. Its entries hold the
    object keys and digests for JSON, Markdown and optional retained audio. Keep both capture
    sources on this one storage and publication path.
  - Composite FKs tying `channel_id` and `thread_id` to `company_id`.
  - `platform`, `encrypted_join_url`, `scheduled_start_at` and `provider_session_id` are nullable.
    A `CHECK` requires `platform` and `encrypted_join_url` for `remote_bot` and requires all four
    to be null for `in_person`.
  - `meeting_audio_chunks`: `(meeting_session_id, seq, company_id, sha256, byte_len, write_state, created_at)`
    with primary key `(meeting_session_id, seq)` and a composite FK tying the session to
    `company_id`. Holds in-person audio between upload and transcription (Batches 02C and 03C).
    Derive an immutable object key from company, session, sequence and content hash. Track
    outstanding writes in the object ledger below.
- **Consent requirement:** Creating or dispatching any `MeetingSession` requires a non-null
  `consent_confirmed_at` / `consent_confirmed_by_user_id` (explicit checkbox on manual dispatch,
  explicit opt-in consent recorded on a calendar auto-join rule in Step 02, or the recorder's
  confirmation that everyone present has been told and has agreed, for an in-person recording).

### Workflow card 01A

**Entry** — Start with the init migration, `src/domain/entities/access_level.rs` and
`src/adapters/persistence/credentials/{mod,envelope}.rs`. Build the state transition function
before writing handlers. Run these cases through both Rust and direct SQL tests.

| Event | Required state and guard | Atomic effect |
| --- | --- | --- |
| Schedule / start | Verified actor and consent, enabled source, valid scope | Insert remote schedule or reserve local capacity and start recording |
| Dispatch | Due remote schedule, capacity held or acquired here | Move to dispatching, record stable request ID |
| Waiting / joined | Matching dispatch, provider handle | Advance to `WaitingRoom` or `InCall`. Accept `Dispatching` → `InCall` when waiting was skipped |
| Ready / finish | Known remote handle with verified readiness, or sealed nonempty recording | Move to transcribing and enqueue one source-specific job |
| Publish artifacts | Current job and all verified manifest entries | Complete and schedule cleanup plus eligible publication |
| Deny / cancel / fail | Applicable active source and matching operation | Close capture, retain unresolved leave and cleanup obligations |
| Delete | Any live or terminal session | Set deletion fence and increment generation. Only 04B finalization marks deleted |

1. Validate source-specific fields, consent actor/time, positive limits and paired lease fields
   with `NOT NULL` and explicit null branches in SQL. Enforce allowed transitions on updates
   with a database guard as well as an expected-state write. Require `(company_id,id)` identities,
   a target channel for shared rows and a matching `threads(company_id,channel_id,id)` for any
   selected thread. Prevent thread-only rows. Add scoped uniqueness for provider account + handle,
   request IDs and job keys, plus ordered partial indexes for due jobs and expiring leases.
2. Parse URLs once into typed targets. Reject credentials, IPs, non-default ports, fragments,
   malformed escapes and lookalike domains. Match complete DNS labels and documented platform
   paths. Treat opaque Teams path components as data. Filter query keys per platform and reject
   duplicate sensitive parameters. Test passcode round trips using redacted diagnostics.
   Extend `CredentialContext` and `CredentialCipher::seal_envelope` / `open_envelope` for distinct
   API key, callback secret and URL slots bound to tenant and row. Cover rotation inventory,
   rewrap and swapped ciphertext. Store secret-bearing values outside work and audit payloads.
3. Add the audit and job records from D3–D4. Implement a private object ledger with key, kind,
   session generation, length, digest, write attempt and state (reserved, verified, purge due,
   purged). Reserve before I/O, verify before exposing and track unfinished attempts through
   cleanup. Extend `FileStorage` with idempotent `delete_object` in `gcs.rs`, `FakeStorage` and
   `InMemoryFileStorage` in `workflow/whatsapp_adapter_tests.rs`. Only a confirmed missing object
   counts as already removed. Exercise permission errors, timeouts and repeat deletion.

**Exit** — On a freshly migrated database, force invalid inserts and state updates directly,
including SQL NULL combinations, a sibling channel's thread and a foreign chunk. Preserve the
constraint names and a passing transition matrix. Hand 01B and 02A typed IDs and job contracts.

**Focused checks:** `meeting_domain_and_schema_` tests verifying platform URL allowlist (rejecting
`file://`, `http://`, localhost, and arbitrary domains), monotonic state transitions on both
source paths (including refusal to cross from one path to the other), the `CHECK` that rejects a
`remote_bot` row without a join URL and an `in_person` row with one, encrypted join-URL storage,
and composite-FK tenancy for sessions and audio chunks.

## Batch 01B — `MeetingBotProvider` port, managed/self-hosted drivers, and lifecycle webhooks

Create `src/application/meetings/ports.rs` and `src/adapters/meetings/`:

- **`MeetingBotProvider` trait:**
  - `dispatch_bot(request) -> ProviderSessionHandle` (passes display name, join URL, max duration
    cap, auto-leave-when-alone policy, signed callback URL)
  - `leave_meeting(provider_session_id)`
  - `fetch_transcript(provider_session_id) -> DiarizedTranscript` (bounded byte size)
  - `delete_provider_media(provider_session_id)` (instructs upstream provider to purge media
    immediately once copied into OpenBots' `FileStorage` or when deleted by the user)
- **ManagedMeetingApiDriver** uses one selected managed API through `guarded_http`.
- **SelfHostedCaptureDriver** uses authenticated internal HTTPS/mTLS to an isolated worker.
  The worker owns browser capture and STT. Supply a versioned request, callback, status and
  purge contract plus conformance fixtures for an independently deployed worker.
- **Lifecycle webhook** at `/webhooks/meetings/{company_slug}` authenticates the bounded raw
  request before decoding and persists a meeting inbox receipt. `MeetingWebhookWorker` claims
  the receipt under lease and schedules retrieval for 03A.

### Workflow card 01B

**Entry** — For `RemoteBot` only, use 01A's scoped IDs. Before coding a managed driver,
record its published API URLs, version, auth and signature scheme, request identity, event IDs,
attendance options, statuses, transcript schema, cancellation and purge semantics. Cite adjacent to
the adapter and retain sanitized request/response fixtures. Test the same port contract for
both drivers. Report unsupported capabilities before activation, including missing display-name,
duration, auto-leave or deletion guarantees.

1. Dispatch with a stable operation ID, visible name, admission deadline and auto-leave policy.
   Bind the returned handle once to its company, provider account and request. Support status
   lookup for missed callbacks and ambiguous outcomes. Use fixed origins, finite timeouts,
   streaming response caps and redirect refusal. Ignore callback-supplied fetch URLs.
2. Follow the raw body pattern in `src/adapters/http/routes/webhooks/resend_api.rs`. Resolve
   the secret from the route and configured account. Cap the stream at 1 MiB, verify the documented
   signature and freshness over exact bytes, then decode a bounded allowlist of event facts.
   Use HMAC only for protocols that specify it. Reject wrong-tenant handles. Persist unique
   (company, provider account, event ID), payload digest, provider handle, kind and event time.
   Acknowledge only after commit. Same ID and digest replays safely. Quarantine conflicting
   digests. Keep early authenticated receipts pending for bounded handle reconciliation.
3. Fence claims as in D3. Map readiness with a known handle directly from `Dispatching`,
   `WaitingRoom` or `InCall` if intermediate events were missed. Poll on status-only completion.
   Ignore stale events after terminal state, while retaining cleanup obligations for late handles.
   Commit receipt disposition and one retrieval intent together. Reconcile callbacks lost in
   transit by polling active handles up to a deadline. Use the same transition owner for both.
4. Compose the route and worker. Test bad signatures before parsing, a callback before dispatch
   acknowledgement, duplicate delivery through two connections, stale lease completion, missing
   events, host denial, empty-call leave and a late success after cancellation.

**Exit** — Show one durable retrieval intent and zero direct publication from the callback.
Exercise purge at the port here and after real artifact commit in 03A.

**Focused checks:** `meeting_provider_webhook_` database-backed tests with a local scripted
provider double verifying signature validation, out-of-order status safety, provider
purge request semantics, and competing-claimant webhook deduplication.

## Batch 01C — `SpeechToTextProvider` port and transcription endpoint driver

An in-person session has no provider that returns a finished transcript, so the core needs one way
to turn stored audio into a `DiarizedTranscript` (Step 03A). Add to
`src/application/meetings/ports.rs` and `src/adapters/meetings/`:

- **`SpeechToTextProvider` trait:**
  - `transcribe(audio_bytes, content_type, language_hint) -> DiarizedTranscript`, with a bounded
    response size.
- **One driver, `TranscriptionEndpointDriver`:**
  - Posts the audio to an OpenAI-style `/audio/transcriptions` endpoint. Qualify each hosted or
    self-hosted profile with its documented multipart fields and response fixtures.
  - Cite the vendor's published API next to the code and test its documented payloads. Apply
    the same evidence standard to Batch 01B's `ManagedMeetingApiDriver`.
  - If the endpoint returns segments without speakers, every segment gets one provenance label,
    `Unattributed`. Speaker separation depends on the endpoint and model the operator configures.
- **Operator configuration, read by `src/infra/config.rs`:** `MEETING_STT_BASE_URL`,
  `MEETING_STT_API_KEY`, `MEETING_STT_MODEL`.
  - The base URL is validated at startup by the rules `parse_base_url` applies in
    `src/infra/memory_config.rs`: HTTPS, or HTTP only for a loopback host, and no credentials,
    query or fragment.
  - The endpoint is deployment-wide, not per company. An operator-set URL can name a private host
    without a per-company SSRF exception, and the company quota and audio cap already bound the
    cost. When the keys are unset, in-person recording is unavailable: `in_person_enabled` cannot
    be turned on and the UI offers no **Record** action.
  - The self-hosted capture worker (Batch 01B) keeps its own STT setting inside its container. Both
    settings may point at the same service.
- **Audio cap** — Use `MAX_IN_PERSON_AUDIO_BYTES = 24 * 1024 * 1024` as the application maximum.
  Check the selected endpoint's documented units and multipart overhead before setting its
  effective maximum. Apply the smaller verified limit at admission, upload, assembly and send.
  Offer a second session for longer recordings. Keep media splitting outside the Rust server.

### Workflow card 01C

**Entry** — Agree the bounded transcript DTO with 03A here. Define the common output and
a source-specific mapping from documented wire fixtures. Track absent time or speaker evidence
explicitly. Never invent speaker identities or segment times.

1. Parse the three STT keys as a complete profile. Absence disables recording. Reject partial
   configuration, invalid origins, userinfo, query and fragment at startup. Bind any private
   destination to operator configuration only. Pin the destination and refuse redirects.
2. Send one bounded multipart file with a generated filename and server-detected type, selected
   model, and supported language/format options. Check actual serialized request length. Limit
   in-flight requests and total request time. Refuse oversize declared and streamed responses
   before parsing. Map supported text-only results to one unattributed segment with unavailable
   times represented explicitly.
3. Classify timeout, throttling and transient server failures separately from authentication,
   unsupported format and malformed results. Bound retry hints. Keep audio, transcript bodies,
   keys and upstream error text out of diagnostics. Test through a local capture server.

**Exit** — Record the profile's accepted formats, maximum file and wire sizes, response mode
and retry classes. Hand 02C the effective cap and 03C a tested adapter.

**Focused checks:** `meeting_stt_driver_` tests against a local scripted endpoint verifying the
documented success payloads with and without speakers, refusal of an oversized response, retryable
versus permanent failure mapping, and that the API key never appears in logs or errors; plus a
configuration test for base-URL validation and for the unset-keys case.
