# 04 — UI, Governance, and Deletion Lifecycle

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Deliver an intuitive **Meetings** workspace inside Desks, Rooms, and Mailbox `/ui` with live call
status, searchable speaker-labeled transcripts, explicit visibility/sharing controls, and a
complete, auditable deletion & retention lifecycle.

Depends on Steps [01](01-meeting-bot-contracts-consent-and-provider-port.md) through
[03](03-transcript-ingestion-and-workflow-handoff.md).

## Batch 04A — Meetings UI, live status, and searchable transcript viewer

Add `src/adapters/http/routes/meetings.rs` and HTMX + daisyUI templates:

- **Meetings panel on Desks, Rooms, and `/ui`:**
  - **Join meeting** form (URL input, target visibility toggle, explicit recording-consent
    acknowledgment checkbox).
  - **Record in-person meeting** form (title, target visibility toggle, the recorder's
    confirmation that everyone present has been told and has agreed), shown only when
    `in_person_enabled` is on and the STT endpoint is configured. It opens the recorder page
    (Batch 02C): a recording indicator that stays visible for the whole session, elapsed and
    remaining time, **Stop**, **Cancel**, and **Upload a file instead**.
  - **Upcoming & Live Calls** list updated via existing SSE/HTMX patterns showing real-time status
    (`Scheduled`, `Waiting room — admit bot`, `In call · 14m`, `Recording · 14m`,
    `Transcribing`, `Completed`) with one-click **Leave meeting** / **Cancel**.
  - **Calendar Auto-Join** settings drawer letting each user toggle specific upcoming meetings or
    recurring series from their connected Google Calendar / Outlook account.
- **Speaker-labeled transcript viewer (`/ui/meetings/{meeting_id}`):**
  - Enforces strict RBAC & `access_level` checks before touching `FileStorage` (mirroring
    `knowledge_view_attachment_denial_precedes_storage_and_filename_access`).
  - Displays timestamped, speaker-labeled turns with client-side search filter, one-click
    **Download Markdown / JSON**, and an **Ask agent about this call** button that opens the
    linked Desk/Room thread.
  - For private requester meetings (`visibility = 'private_requester'`), provides an explicit
    **Share transcript with Desk/Room** action that transitions visibility to `channel_shared`,
    ingests into the thread (Step 03B), and emits an audit event.
  - Shows the session's source. When an in-person transcript has only the `Unattributed` speaker,
    the viewer says the speakers were not separated instead of showing a speaker column.
  - For a `Failed` in-person session, offers the requester **Download audio** (the stored chunks
    joined in order), behind the same checks as the transcript.

**Focused checks:** `ui_meetings_authorization_` tests proving:
- Private meeting transcripts return `404` to every other user—including company admins who are
  not the requester—until explicitly shared.
- Shared transcripts respect channel membership and `access_level` bounds before any `FileStorage`
  read occurs.
- The recorder page and **Download audio** return `404` to everyone but the requester, and the
  **Record** action is absent when `in_person_enabled` is off or the STT endpoint is unset.

## Batch 04B — Complete deletion cascade and automated retention reaper

Create `src/application/meetings/deletion.rs`:

- **Immediate user/admin deletion (`DELETE /api/companies/{company_id}/meetings/{meeting_id}`):**
  - Authorized for the meeting's requester or company Owner/Root Admin (for shared meetings).
  - If the bot is still `Scheduled`, `WaitingRoom`, or `InCall`, cancels/leaves the call first. If
    an in-person session is still `Recording`, it stops accepting chunks first.
  - Adds `delete_object` to the `FileStorage` trait and its implementations
    (`src/adapters/storage/`). The trait can store and read objects today but cannot delete them.
  - Deletes transcript JSON, Markdown, audio blobs and in-person audio chunks (objects and
    `meeting_audio_chunks` rows) from `FileStorage`, and for `remote_bot` sessions calls
    `MeetingBotProvider::delete_provider_media` as a belt-and-suspenders purge.
  - Replaces any shared thread attachment reference with a redacted tombstone (`[Meeting transcript
    deleted]`), enqueues memory-service deletion/tombstone notifications if the thread was indexed
    by `services/memory`, transitions `meeting_sessions.status = 'deleted'`, and records
    `meeting.deleted` in `organization_audit_events` (Plan 04).
- **Retention reaper:**
  - Scheduled bounded job purges meetings older than `company_meeting_settings.transcript_retention_days`
    (default 90 days) through the exact same deletion cascade pipeline.

**Focused checks:** `meeting_deletion_cascade_` database-backed tests verifying that after deletion,
`FileStorage` returns NotFound for all meeting keys, download routes return `404`, thread history
no longer leaks transcript text, and `meeting.deleted` is audited. The same holds for an in-person
session deleted while `Recording`, while `Transcribing`, and after `Failed`: no chunk object or row
remains, and a chunk upload that races the deletion is refused.
