# 04 — UI, Governance, and Deletion Lifecycle

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Deliver an intuitive **Meetings** workspace inside Desks, Rooms, and Mailbox `/ui` with live call
status, searchable speaker-labeled transcripts, explicit visibility/sharing controls, and a
complete, auditable deletion & retention lifecycle.

Depends on Steps [01](01-meeting-bot-contracts-consent-and-provider-port.md) through
[03](03-transcript-ingestion-and-workflow-handoff.md) and [decisions D1–D5](README.md#architecture-decisions).

## Batch 04A — Meetings UI, live status, and searchable transcript viewer

Extend `src/adapters/http/routes/meetings.rs` from 02 and add HTMX + daisyUI templates.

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
    **Download Markdown / JSON**, and an **Ask agent about this call** button for shared meetings that opens the
    authorized Desk/Room thread.
  - For private requester meetings (`visibility = 'private_requester'`), provides an explicit
    **Share transcript with Desk/Room** action that transitions visibility to `channel_shared`,
    ingests into the thread (Step 03B), and emits an audit event.
  - Shows the session's source. When an in-person transcript has only the `Unattributed` speaker,
    the viewer says the speakers were not separated instead of showing a speaker column.
  - For a `Failed` in-person session, offers the requester **Download audio** (the stored chunks
    joined in order), behind the same checks as the transcript.

### Workflow card 04A

**Entry** — Trace `src/adapters/http/routes/ui_attachments.rs` through `load_viewable_inbox`,
`readable_thread` and the post-storage `get_thread_message_view` check. Extend these protections
to lists, live updates, direct links, API responses, search, history and downloads.

| Action | Required current authority | Denial proof |
| --- | --- | --- |
| List or view private | Requester with current company access and level | Other user, including owner, sees no row, count, title or event |
| View shared | Current target reader with sufficient clearance and applicable Room roster | Removed member and lower-level agent receive no transcript or identifier |
| Capture, finish, leave, cancel, recover failed audio | Current requester, permitted scope and applicable state | Peer cannot mutate, read audio or force an object read |
| Share | Private completed session, requester, current target write and level checks | A second destination cannot receive a copy |
| Delete | Requester, or company owner/root admin for a shared session | Private administration grants no access |

1. Derive the active company from authenticated scope. Return indistinguishable `404` for hidden
   resources before filename, metadata or storage access. Recheck after asynchronous reads and
   before returning bytes or headers. Serve private downloads with safe filenames, accurate
   types, attachment disposition and no-store caching. Test the ordinary thread attachment
   route with the same digest, including after deletion.
2. Submit explicit target and visibility from the live form. Use CSRF protection, per-action
   progress feedback and stable operation IDs on retry. For share, lock the session and bind
   the chosen target, enqueue 03B and append the audit event together. Show pending publication
   until the link exists. Live updates carry IDs/revisions only to authorized subscribers.
   Refresh visible state after reconnect and ignore stale responses after navigation.
3. On the recorder page, check supported MIME types against 01C before starting. Confirm consent,
   obtain permission and create a server session before beginning capture. Release tracks on
   denial, failed start, stop, cancel and navigation. Show persistent recording state, byte
   and time limits and upload progress. Wake lock is best effort. Bound queued slices, split
   oversized blobs, keep order and reuse sequence on retry. Wait for the final data event
   and server acknowledgements before finish. Show interrupted or partial status on failure.
4. Render escaped text and plain speaker labels. Search only authorized turns. Paginate large
   transcripts, avoiding hidden unauthorized DOM content. Test real mounted pages in both
   themes with microphone and wake-lock doubles, permission denial, navigation during upload,
   duplicate clicks and a revoked session. Register the browser test in `scripts/check.sh`.

**Exit** — Capture HTTP assertions and browser results for a Desk, Room and private recording.
Pause a download mid-read, revoke the viewer and prove no bytes leave. Verify a concurrent
share replay yields one target, message and audit event.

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
  - If the bot is still `Scheduled`, `WaitingRoom`, or `InCall`, cancels/leaves the call first. The
    deletion fence immediately stops new uploads and effects.
  - Uses the private `delete_object` operation introduced in 01A for JSON, Markdown, retained
    audio and chunks. Reconciles outstanding remote media purge obligations.
  - Redacts shared thread content and attachments, removes derived transcript data, completes
    required memory tombstones and persists `meeting.deleted` through the D4 audit owner.
- **Retention reaper:**
  - Scheduled bounded job purges meetings older than `company_meeting_settings.transcript_retention_days`
    (default 90 days) through the exact same deletion cascade pipeline.

### Workflow card 04B

**Entry** — Inventory every reference from 01A's ledger and 03B's publication, run and memory
lineage. Include company teardown. Preserve cleanup work and the credentials needed for purge
when a parent is removed. Trace `src/adapters/persistence/memory/` and `services/memory/` for
the actual deletion granularity. If per-source erasure is missing, add scoped tombstone delivery
and acknowledgement before allowing meeting content into that index. Never erase a whole
unrelated namespace to remove one meeting.

1. In one transaction check current deletion authority, lock the session, set the D5 fence,
   increment generation, invalidate capture and publication work and persist cleanup obligations.
   Ensure every read path hides fenced content immediately. Reply pending until completion.
   Duplicate requests return the same operation to an authorized caller.
2. Reconcile dispatches with unknown results. Leave live bots, release capacity on confirmed exit
   and retry provider purge. Cancel outstanding STT work. Track every reserved writer until it
   has stopped or its bounded upload has settled. Recheck late keys after cancellation and
   delete again if a delayed write succeeded. An initial missing object while a writer is active
   cannot settle that key. Test with a storage double that completes after cancellation.
3. Remove all manifest objects and pending attempts. Scrub titles, URLs, summaries, speaker lists,
   derived chunks, search projections, message and attachment references, previews and indexed
   copies. Use the thread owner's redaction path or add one with a stable message tombstone
   `[Meeting transcript deleted]`. Preserve referential integrity and idempotency receipts.
   Revoke workflow source reads, cancel dependent pending effects and verify replay cannot
   republish. Require memory acknowledgement for any indexed source.
4. Mark each obligation independently and retry only unfinished work. Emit `meeting.deleted`
   once with minimal identifiers in the final transaction. Hold failures as visible pending
   cleanup, with bounded retries and operator redrive. Never report success on a provider timeout.
   Private requester access, prior downloads, delivered mail and endpoint retention must be
   described accurately in the UI.
5. Calculate retention from terminal time using the current company policy, including failed
   recordings. Claim bounded due pages by deadline and ID. Race the reaper with manual delete
   using this same operation. Include an overdue active-session sweep so a crashed worker
   cannot extend retention indefinitely.

**Exit** — For each source and state, observe immediate hiding, then verify every key is absent
and the audit count is one. Kill and resume cleanup between object removal and receipt commit.
Prove a failed purge remains pending, a second deletion is harmless and sibling data survives.

**Focused checks:** `meeting_deletion_cascade_` database-backed tests verifying that after deletion,
`FileStorage` returns NotFound for all meeting keys, download routes return `404`, thread history
no longer leaks transcript text, and `meeting.deleted` is audited. The same holds for an in-person
session deleted while `Recording`, while `Transcribing`, and after `Failed`: no chunk object or row
remains, and a chunk upload that races the deletion is refused.
