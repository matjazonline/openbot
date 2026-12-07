# 02 — Calendar Auto-Join and Manual Dispatch

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Give users two safe, predictable ways to send an OpenBots meeting bot to a call: (1) one-click
manual dispatch from a Desk, Room, or chat thread, and (2) explicit opt-in **Calendar Auto-Join**
backed by Google Calendar and Microsoft Outlook OAuth grants from Plan 05.

Depends on [01 — Meeting bot contracts, consent, and provider port](01-meeting-bot-contracts-consent-and-provider-port.md)
and [plan/.archive/05-saas-integration-catalog](../.archive/05-saas-integration-catalog/01-declarative-oauth-and-connector-registry.md).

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
