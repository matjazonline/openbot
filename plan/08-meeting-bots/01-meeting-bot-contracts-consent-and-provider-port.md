# 01 — Meeting Bot Contracts, Consent, and Provider Port

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Introduce the `MeetingSession` domain state machine for both capture sources (a bot in a remote
call, or an in-person recording), strict meeting-URL & consent validation, the pluggable
**`MeetingBotProvider` port**, durable signed provider status webhook ingestion, and the
**`SpeechToTextProvider` port** that turns in-person audio into a transcript.

Depends on `src/application/transport/inbox.rs`, `src/adapters/guarded_http.rs`, and
`src/adapters/crypto/`.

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
    `Deleted`
  - A session never enters a state that belongs only to the other source's path.
- **Schema (`meeting_sessions` and `company_meeting_settings`):**
  - `company_meeting_settings`: `(company_id, enabled, provider_kind, encrypted_provider_api_key, encrypted_webhook_secret, default_bot_display_name, max_concurrent_meetings, max_meeting_duration_minutes, transcript_retention_days, allow_audio_retention, in_person_enabled)`
  - `meeting_sessions`: `(id, company_id, channel_id, thread_id, requested_by_user_id, source: 'remote_bot' | 'in_person', visibility: 'private_requester' | 'channel_shared', access_level, platform, encrypted_join_url, meeting_title, scheduled_start_at, provider_session_id, status, consent_confirmed_at, consent_confirmed_by_user_id, transcript_object_key, transcript_sha256, audio_object_key, duration_seconds, failure_reason, lease_execution_id, lease_expires_at, created_at, updated_at)`
  - Composite FKs tying `channel_id` and `thread_id` to `company_id`.
  - `platform`, `encrypted_join_url`, `scheduled_start_at` and `provider_session_id` are nullable.
    A `CHECK` requires `platform` and `encrypted_join_url` for `remote_bot` and requires all four
    to be null for `in_person`.
  - `meeting_audio_chunks`: `(meeting_session_id, seq, company_id, sha256, byte_len, created_at)`
    with primary key `(meeting_session_id, seq)` and a composite FK tying the session to
    `company_id`. Holds in-person audio between upload and transcription (Batches 02C and 03C).
    The object key is derived from `(company_id, meeting_session_id, seq)`, not stored.
- **Consent requirement:** Creating or dispatching any `MeetingSession` requires a non-null
  `consent_confirmed_at` / `consent_confirmed_by_user_id` (explicit checkbox on manual dispatch,
  explicit opt-in consent recorded on a calendar auto-join rule in Step 02, or the recorder's
  confirmation that everyone present has been told and has agreed, for an in-person recording).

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
- **Two clean driver implementations behind one port:**
  1. `ManagedMeetingApiDriver`: integrates with standard hosted meeting-bot APIs (e.g., Recall.ai
     / Attendee-compatible REST endpoints) through `guarded_http`.
  2. `SelfHostedCaptureDriver`: talks over authenticated internal HTTPS/mTLS to an optional
     isolated self-hosted capture worker container (browser + audio capture + configured STT
     endpoint—Ollama/Whisper/Deepgram/OpenAI) so air-gapped/privacy-strict self-hosters need zero
     third-party meeting SaaS.
- **Signed lifecycle webhook (`/webhooks/meetings/{company_slug}`):**
  - Verifies provider HMAC signature before storing into `InboundEventInbox`.
  - `MeetingWebhookWorker` claims events under `ExecutionLease`, ignores out-of-order stale status
    transitions safely, and triggers Step 03 transcript ingestion on `Transcribing`/`Completed`.

**Focused checks:** `meeting_provider_webhook_` database-backed tests with a local scripted
provider double verifying signature validation, out-of-order status safety, automatic provider
media purge after ingestion, and competing-claimant webhook deduplication.

## Batch 01C — `SpeechToTextProvider` port and transcription endpoint driver

An in-person session has no provider that returns a finished transcript, so the core needs one way
to turn stored audio into a `DiarizedTranscript` (Step 03A). Add to
`src/application/meetings/ports.rs` and `src/adapters/meetings/`:

- **`SpeechToTextProvider` trait:**
  - `transcribe(audio_bytes, content_type, language_hint) -> DiarizedTranscript`, with a bounded
    response size.
- **One driver, `TranscriptionEndpointDriver`:**
  - Posts the audio to an OpenAI-style `/audio/transcriptions` endpoint. The same request shape is
    served by hosted vendors and by self-hosted Whisper servers, so air-gapped installs point it at
    their own server and need no third party.
  - Write the driver against the vendor's published API page, cite that page next to the code, and
    test with the payloads it documents. The Composio and Pipedream gateway bridges were refused at
    startup because they never matched their vendors' APIs; the same rule applies to Batch 01B's
    `ManagedMeetingApiDriver`.
  - If the endpoint returns segments without speakers, every segment gets one provenance label,
    `Unattributed`. The plan does not promise speaker separation for in-person meetings; it
    depends on the endpoint and model the operator configures.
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
- **Audio cap (`MAX_IN_PERSON_AUDIO_BYTES`):** 24 MiB per session, so one recording fits in one
  request to an endpoint with a 25 MB upload limit. Confirm the limit on the vendor's page when
  implementing. Splitting audio would need media tooling in the Rust server, which this plan rules
  out, so a longer meeting is recorded as a second session.

**Focused checks:** `meeting_stt_driver_` tests against a local scripted endpoint verifying the
documented success payloads with and without speakers, refusal of an oversized response, retryable
versus permanent failure mapping, and that the API key never appears in logs or errors; plus a
configuration test for base-URL validation and for the unset-keys case.
