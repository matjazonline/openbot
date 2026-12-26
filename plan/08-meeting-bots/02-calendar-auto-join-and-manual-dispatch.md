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
Batch 02C uses 01A, 01C and the shared quota transaction from 02A. Apply
[decisions D1–D5](README.md#architecture-decisions) to every entry point.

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

### Workflow card 02A

**Entry** — Reuse 01A's schema and 01B's dispatch handle. Add company settings read/update
and activation under `CompanyMembership::administers_company`. Require a settings revision on
write. Show masked readiness and rotation controls. Verify private storage, driver capabilities,
bounded limits and current policy before enabling the relevant source.

1. Mount a company-scoped create action and meeting-scoped leave/cancel actions under
   `/api/companies/{company_id}/meetings`. Resolve the signed-in actor, current team role,
   Desk posting rights or Room roster, requested level and thread. Check CSRF for browser
   mutations. Reject missing consent before scheduling any work. For chat, authenticate the
   linked sender and store a single-use, expiring confirmation scoped to actor, target, URL
   digest and visibility. Store the URL encrypted. Consume the confirmation in the create
   transaction. A second actor or changed target requires fresh confirmation.
2. Serialize admission by locking the company settings row first, then the selected session.
   Give manual and recording starts an actor-scoped idempotency key and request digest.
   Reauthorize replays, return the original session for identical requests, conflict on changed
   input. Count durable capacity reservations under this lock. Immediate dispatch and recording
   reserve now, future schedules reserve only at dispatch. Do not double charge the worker.
   A full company receives a bounded refusal with no bot intent.
3. Keep the reservation through active capture, including unknown dispatch and pending leave.
   Release it once on confirmed exit, definitive refusal or sealing a recording. Reconcile
   unresolved handles against provider status and the enforced duration cap. If leave wins
   during dispatch, persist cancellation, invalidate pending work and leave any late handle.
   Enqueue compensating leave even if the original worker lost its lease.
4. Recheck account, consent, current target access and settings at worker claim and just before
   sending. A disabled company cancels future joins, closes active capture and keeps cleanup
   runnable. Test the actual HTTP and chat confirmation handlers against the same service.

**Exit** — Race two independent connections for the final slot. Show one reservation, a single
provider request, safe replay after a lost response and release after leave. Repeat with 02C.

**Focused checks:** `meeting_manual_dispatch_` database-backed tests including a
competing-claimants quota test proving concurrent dispatches cannot exceed
`max_concurrent_meetings`.

## Batch 02B — Opt-in Google Calendar & Outlook auto-join scheduler

Create `src/application/meetings/calendar_sync.rs`:

- **Schema (`meeting_calendar_rules`):**
  - `(id, company_id, user_id, integration_account_id, use_grant_id, rule_revision, calendar_provider: 'google_calendar' | 'microsoft_outlook', calendar_id, target_channel_id, join_mode: 'selected_events_only' | 'matching_title_prefix' | 'all_owned_meetings_with_link', title_filter, default_visibility, consent_confirmed_at, enabled, last_synced_at, next_sync_at, lease_execution_id, lease_expires_at)`
  - Default mode is **`selected_events_only`** (user explicitly toggles on specific meetings or a
    recurring series in the Meetings UI); broader opt-in filters require explicit user confirmation
    and always ignore declined or private-flagged calendar events.
- **Leased `MeetingCalendarSyncWorker` & `MeetingDispatchWorker`:**
  - `MeetingCalendarSyncWorker` polls upcoming 24h calendar events through `LocalIntegrationGateway`
    (reusing Plan 05's `google_calendar` / `microsoft_outlook` OAuth refresh lock), extracts
    validated `MeetingJoinUrl`s, and upserts `meeting_sessions` (`Scheduled`) deduplicated by
    rule and stable occurrence identity (see 02B below).
  - If a calendar event is cancelled or rescheduled upstream before start, updates or cancels the
    `Scheduled` session cleanly.
  - `MeetingDispatchWorker` claims due sessions 60 seconds before `scheduled_start_at` under
    `ExecutionLease` and dispatches via `MeetingBotProvider` under the D4 egress policy.

### Workflow card 02B

**Entry** — Inspect `src/application/integrations/gateway.rs`, `integration_accounts`,
`integration_use_grants` and the `google_calendar` and `microsoft_outlook` definitions in
`src/application/integrations/manifests/definitions/`. Google's list operation accepts calendar ID
and time bounds. Outlook's list accepts only `top` on the primary events path. Neither exposes
the full occurrence scan required here.

1. Use owner confirmation and `GrantGateway` for a revocable calendar read grant. Resolve it
   through the normal authorization path to `ExecutionGateway::execute_http`. If the gateway
   lacks a scheduler consumer, implement its scoped grant identity, validation, execution and
   revocation together. Never impersonate a workflow run. Require the exact owner, account,
   provider, current authorization revision, calendar and read capability at sync and dispatch.
2. Add narrowly scoped read operations for a bounded instance window, continuation and pre-join
   revalidation. Verify provider documentation for recurring exceptions, cancellations, time
   zones and paging. Update manifest policies, input schemas, fixtures and integration docs.
   Validate opaque continuations against the same account, origin, path and time window.
   Bound pages, bytes and occurrences. Do not follow a feed-supplied arbitrary next URL.
3. Store explicit selections by rule and event/series, with occurrence exclusions taking
   precedence. Bind consent to rule revision, destination and filter. Use a provider-stable
   occurrence ID or series ID plus original instance time, scoped by company, rule and calendar.
   Store current start separately in UTC. A moved occurrence updates its original session.
   Declined, private, cancelled, ambiguous or invalid-link events cannot qualify. Require
   verified organizer ownership in owned-only mode.
4. Claim one rule, stage the bounded 24-hour scan by generation and advance the checkpoint only
   after the final page. A partial scan cannot establish absence. Apply explicit cancellations
   promptly. Fence edits, revocations and stale scans by rule revision. Invalidate old scheduled
   work on reschedule. At T−60s refresh the occurrence, verify its current selection, link and
   consent, then compare the revision again inside 02A's reservation transaction. On uncertainty
   retry only within the join window, expiring unconfirmed work at the meeting start.

**Exit** — Replay both providers through real manifest authorization with scripted network I/O.
Move a recurring exception across a daylight-saving boundary, interrupt page two, revoke between
poll and claim, and race reschedule with two dispatchers. Assert the exact joined occurrence IDs.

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
  - `seq` is contiguous from 0. Reserve the next entry and account for its bytes transactionally.
    Store the private object and seal the row using the protocol below. Same sequence and digest
    replay or repair the reservation. A different digest returns `409`.
- **Browser recorder:** the recorder page (Step 04A) uses `MediaRecorder` at a fixed low audio
  bitrate, cuts a slice every few seconds and uploads slices in order with retry. It requests a
  screen wake lock. Warn that a locked phone or closed tab can interrupt capture.
- **Upload a file:** the same page slices a chosen audio file into the same chunk requests. There
  is no second server path.
- **Finish (`POST .../finish`) and cancel:** finish moves `Recording` -> `Transcribing` and
  enqueues the leased transcription job (Batch 03C); it is idempotent. Cancel moves the session to
  `Cancelled` and deletes its chunks.
- **Abandoned recordings:** a `Recording` session that receives no chunk for 5 minutes is finished
  by the transcription worker's sweep for usable microphone audio or a verified complete file.
  Cancel empty recordings and incomplete files. Mark interrupted microphone recordings as
  partial. Only confirmed uploads are recoverable.
- In-person capture starts only from the recorder page. A file upload requires no microphone.

### Workflow card 02C

**Entry** — Mount start, chunk, finish and cancel on the authenticated company router.
Use 01C's accepted container intersection and effective size limit. Record the start mode
(microphone or file), expected file length for uploads, server start time, next sequence,
reserved bytes and last verified progress.

1. Check requester, current authority, source, status, deletion fence and deadline before reading
   a body. Reject oversize declared lengths and stop chunked streams at 1 MiB plus one byte.
   Reject empty data and bound the count to 4096 chunks per session. Detect the container once
   from the first bytes. Later slices can be continuations. Persist the detected type.
2. Under the session lock, repeat checks and reserve at most one outstanding sequence. Enforce
   the byte total including reservations using checked arithmetic. Register the immutable key
   and writer in 01A's ledger. Outside the transaction write privately, verify length and digest,
   then conditionally seal and advance the cursor once. A duplicate waits for the winner or
   repairs an expired reservation using identical bytes. A stale completion schedules cleanup.
   Only a verified chunk refreshes the inactivity clock.
3. Finish carries an expected last sequence and total bytes. Require a contiguous, verified,
   nonempty prefix matching both and no pending write. Freeze the manifest, release the slot
   and enqueue one job atomically. Duplicate finish returns the original receipt. Cancel wins
   by fencing writers and queuing deletion. Route expiry, quota stop and the five-minute sweep
   through these same transitions. Reconcile a stuck reservation before sealing a partial
   microphone recording. Cancel an incomplete file upload to avoid transcribing truncated files.
4. The duration guard measures server capture time. For a file, check actual media duration
   through the configured media service before accepting a result. Document supported modes
   if duration cannot be verified. Test limit−1, limit and limit+1, an unpolled denied body,
   lost acknowledgement, concurrent finish/cancel and a blocked storage write during deletion.

**Exit** — Hand 03C an ordered immutable manifest and one job. Prove no orphan writer or charged
slot remains after recovery. Reuse these routes in 04A's browser journey.

**Focused checks:** `meeting_in_person_capture_` database-backed tests:
- Start is refused without consent, without `in_person_enabled`, and when the STT keys are unset.
- Competing in-person starts and bot dispatches together cannot exceed `max_concurrent_meetings`.
- A non-requester gets `404` before the body is read (the pattern in
  `knowledge_scope_upload_http_requires_first_unit_and_rejects_before_collecting_file_body`).
- A gap in `seq`, an unknown container, an oversized chunk, a chunk past the byte or duration cap,
  and a chunk after finish are each refused.
- Competing uploads of the same `seq` leave exactly one row; the same hash succeeds for both, a
  different hash gets `409`.
- The sweep finishes recoverable microphone audio and cancels empty or incomplete file uploads.
