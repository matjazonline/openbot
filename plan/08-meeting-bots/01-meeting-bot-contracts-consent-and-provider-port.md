# 01 — Meeting Bot Contracts, Consent, and Provider Port

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Introduce the `MeetingSession` domain state machine, strict meeting-URL & consent validation, the
pluggable **`MeetingBotProvider` port**, and durable signed provider status webhook ingestion.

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
- **Explicit monotonic state machine (`MeetingSessionStatus`):**
  - `Scheduled` -> `Dispatching` -> `WaitingRoom` -> `InCall` -> `Transcribing` -> `Completed`
  - Terminal failure/exit states: `DeniedPermission`, `Cancelled`, `Failed`, `Deleted`
- **Schema (`meeting_sessions` and `company_meeting_settings`):**
  - `company_meeting_settings`: `(company_id, enabled, provider_kind, encrypted_provider_api_key, encrypted_webhook_secret, default_bot_display_name, max_concurrent_meetings, max_meeting_duration_minutes, transcript_retention_days, allow_audio_retention)`
  - `meeting_sessions`: `(id, company_id, channel_id, thread_id, requested_by_user_id, visibility: 'private_requester' | 'channel_shared', access_level, platform, encrypted_join_url, meeting_title, scheduled_start_at, provider_session_id, status, consent_confirmed_at, consent_confirmed_by_user_id, transcript_object_key, transcript_sha256, audio_object_key, duration_seconds, failure_reason, lease_execution_id, lease_expires_at, created_at, updated_at)`
  - Composite FKs tying `channel_id` and `thread_id` to `company_id`.
- **Consent requirement:** Creating or dispatching any `MeetingSession` requires a non-null
  `consent_confirmed_at` / `consent_confirmed_by_user_id` (either explicit checkbox on manual
  dispatch or explicit opt-in consent recorded on a calendar auto-join rule in Step 02).

**Focused checks:** `meeting_domain_and_schema_` tests verifying platform URL allowlist (rejecting
`file://`, `http://`, localhost, and arbitrary domains), monotonic state transitions, encrypted
join-URL storage, and composite-FK tenancy.

## Batch 01B — `MeetingBotProvider` port, managed/self-hosted drivers, and lifecycle webhooks

Create `src/application/meetings/ports.rs` and `src/adapters/meetings/`:

- **`MeetingBotProvider` trait:**
  - `dispatch_bot(request) -> ProviderSessionHandle` (passes display name, join URL, max duration
    cap, auto-leave-when-alone policy, signed callback URL)
  - `leave_meeting(provider_session_id)`
  - `fetch_transcript(provider_session_id) -> DiarizedTranscript` (bounded byte size)
  - `delete_provider_media(provider_session_id)` (instructs upstream provider to purge media
    immediately once copied into OpenBots' `ObjectStore` or when deleted by the user)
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
