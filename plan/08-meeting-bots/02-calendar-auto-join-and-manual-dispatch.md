# 02 — Calendar Auto-Join, Manual Dispatch, and In-Person Recording

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Give users two safe, predictable ways to send an OpenBots meeting bot to a call: (1) one-click
manual dispatch from a Desk, Room, or chat thread, and (2) explicit opt-in **Calendar Auto-Join**
backed by Google Calendar and Microsoft Outlook OAuth grants from Plan 05.

Batch 02C adds the capture path for in-person meetings, where there is no call to join: the
requester records the room, or uploads an audio file, from `/ui`.

Depends on [01 — Meeting bot contracts, consent, and provider port](01-meeting-bot-contracts-consent-and-provider-port.md)
and [plan/.archive/05-saas-integration-catalog](../.archive/05-saas-integration-catalog/01-declarative-oauth-and-connector-registry.md).
Batch 02C needs Step 01 only (Batches 01A and 01C).

## Batch 02A — Manual dispatch and concurrent meeting quota guard

Create `src/application/meetings/dispatch.rs`:

- **Manual dispatch use case (`DispatchMeetingBot`):**
  - Authorizes the signed-in user to post into the target Desk/Room (or their personal scope),
    verifies company meeting feature enabled + `consent_confirmed = true`, validates
    `MeetingJoinUrl`, enforces `max_concurrent_meetings` atomically inside a PostgreSQL
    transaction, and enqueues an immediate leased dispatch job.
  - Supports **Leave meeting** at any point (`WaitingRoom` or `InCall`), invoking
    `MeetingBotProvider::leave_meeting` idempotently and updating status to `Cancelled`.
- **Chat command bridge:**
  - Accepts explicit `/join-meeting <url>` actions in `/ui` Mailbox/Rooms (and Plan 03 chat
    channels) that respond with a confirmation card stating recording permission and target
    visibility before dispatching—never silently joining a bare URL pasted in conversation.

**Focused checks:** `meeting_manual_dispatch_` database-backed tests including a
competing-claimants quota test proving concurrent dispatches cannot exceed
`max_concurrent_meetings`.

## Batch 02B — Opt-in Google Calendar & Outlook auto-join scheduler

Create `src/application/meetings/calendar_sync.rs`:

- **Schema (`meeting_calendar_rules`):**
  - `(id, company_id, user_id, vault_account_id, calendar_provider: 'google_calendar' | 'microsoft_outlook', calendar_id, target_channel_id, join_mode: 'selected_events_only' | 'matching_title_prefix' | 'all_owned_meetings_with_link', title_filter, default_visibility, consent_confirmed_at, enabled, last_synced_at, next_sync_at, lease_execution_id, lease_expires_at)`
  - Default mode is **`selected_events_only`** (user explicitly toggles on specific meetings or a
    recurring series in the Meetings UI); broader opt-in filters require explicit user confirmation
    and always ignore declined or private-flagged calendar events.
- **Leased `MeetingCalendarSyncWorker` & `MeetingDispatchWorker`:**
  - `MeetingCalendarSyncWorker` polls upcoming 24h calendar events through `LocalIntegrationGateway`
    (reusing Plan 05's `google_calendar` / `microsoft_outlook` OAuth refresh lock), extracts
    validated `MeetingJoinUrl`s, and upserts `meeting_sessions` (`Scheduled`) deduplicated by
    `(rule_id, external_calendar_event_id, instance_start_at)`.
  - If a calendar event is cancelled or rescheduled upstream before start, updates or cancels the
    `Scheduled` session cleanly.
  - `MeetingDispatchWorker` claims due sessions 60 seconds before `scheduled_start_at` under
    `ExecutionLease` and dispatches via `MeetingBotProvider` (skipping sandbox companies per
    Plan 01).

**Focused checks:** `meeting_calendar_sync_` database-backed tests with mocked Google Calendar and
Microsoft Graph feeds:
- Deduplicates recurring event instances cleanly across repeated syncs.
- Cancelled or declined calendar events never dispatch a bot.
- Competing `MeetingDispatchWorker` instances dispatch exactly one bot per scheduled meeting.

## Batch 02C — In-person recording and audio upload

Create `src/application/meetings/in_person.rs` and add its routes to
`src/adapters/http/routes/meetings.rs`:

- **Start (`StartInPersonRecording`):**
  - Applies the same authorization, feature and consent checks as `DispatchMeetingBot`
    (Batch 02A), and additionally requires `in_person_enabled`.
  - Creates the `meeting_sessions` row with `source = 'in_person'` and status `Recording` inside
    the same transaction as the `max_concurrent_meetings` guard. A `Recording` session counts
    toward that cap.
  - The consent text asks the recorder to confirm that everyone present has been told and has
    agreed. It does not say that this makes the recording lawful.
- **Chunk upload (`PUT /api/companies/{company_id}/meetings/{meeting_id}/audio/{seq}`):**
  - Only the requester may upload, and only while the session is `Recording`. Everyone else gets
    `404`. Authorization and state checks run before the body is read.
  - Each request body is limited to 1 MiB. The first chunk's leading bytes must match one of a
    closed list of audio containers (WebM, MP4/M4A, MP3, WAV, Ogg); the declared content type is
    not trusted.
  - `seq` is contiguous from 0. The handler inserts the `meeting_audio_chunks` row in a
    transaction that also checks the running total against `MAX_IN_PERSON_AUDIO_BYTES` and the
    elapsed time against `max_meeting_duration_minutes`, then stores the bytes with
    `FileStorage::store_object` in the private bucket.
  - A repeated `seq` with the same SHA-256 stores the same bytes again and succeeds, so a retry
    after a crash between the row and the object repairs it. A repeated `seq` with a different
    hash is `409`.
- **Browser recorder:** the recorder page (Step 04A) uses `MediaRecorder` at a fixed low audio
  bitrate, cuts a slice every few seconds and uploads slices in order with retry. It requests a
  screen wake lock. Browsers stop recording when a phone locks or the tab closes; the page says so
  before recording starts.
- **Upload a file:** the same page slices a chosen audio file into the same chunk requests. There
  is no second server path.
- **Finish (`POST .../finish`) and cancel:** finish moves `Recording` -> `Transcribing` and
  enqueues the leased transcription job (Batch 03C); it is idempotent. Cancel moves the session to
  `Cancelled` and deletes its chunks.
- **Abandoned recordings:** a `Recording` session that receives no chunk for 5 minutes is finished
  by the transcription worker's sweep if it has at least one chunk, and cancelled otherwise. A
  closed tab therefore loses at most the last slice that was not uploaded.
- There is no chat command and no calendar rule for in-person recording. It needs the device
  microphone, so it starts only from the recorder page.

**Focused checks:** `meeting_in_person_capture_` database-backed tests:
- Start is refused without consent, without `in_person_enabled`, and when the STT keys are unset.
- Competing in-person starts and bot dispatches together cannot exceed `max_concurrent_meetings`.
- A non-requester gets `404` before the body is read (the pattern in
  `knowledge_scope_upload_http_requires_first_unit_and_rejects_before_collecting_file_body`).
- A gap in `seq`, an unknown container, an oversized chunk, a chunk past the byte or duration cap,
  and a chunk after finish are each refused.
- Competing uploads of the same `seq` leave exactly one row; the same hash succeeds for both, a
  different hash gets `409`.
- The sweep finishes an abandoned session that has chunks and cancels one that has none.
