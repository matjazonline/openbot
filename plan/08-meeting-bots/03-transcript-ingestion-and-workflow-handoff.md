# 03 — Transcript Ingestion and Workflow Handoff

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Convert raw provider transcripts into normalized, speaker-labeled OpenBots artifacts stored in
`ObjectStore`, ingest them cleanly into the target Desk or Room thread (leveraging OpenBots'
existing quiet/context-only ingestion), and admit deterministic post-meeting workflows through
`TriggerAdmissionService`.

Depends on [01 — Meeting bot contracts, consent, and provider port](01-meeting-bot-contracts-consent-and-provider-port.md),
existing `ObjectStore` (`src/adapters/storage/`), quiet-context thread ingestion
(`src/application/use_cases/thread/`), and
[plan/.archive/07-external-event-triggers](../.archive/07-external-event-triggers/01-unified-trigger-contracts-and-admission-spine.md).

## Batch 03A — Diarized transcript normalization and `ObjectStore` custody

Create `src/application/meetings/transcript.rs`:

- **Canonical `DiarizedTranscript` schema (JSON + readable Markdown rendering):**
  - Metadata: `meeting_session_id`, `platform`, `title`, `started_at`, `ended_at`,
    `duration_seconds`, `language`, `speakers: Vec<TranscriptSpeakerLabel>` (provenance-only
    labels, never auto-linked to internal `Principal` IDs).
  - Bounded `segments`: `(seq, start_ms, end_ms, speaker_label, text)` with strict total byte cap
    (e.g., 10 MiB raw transcript JSON) and Unicode sanitization
    (`src/domain/entities/unicode_sanitization.rs`).
- **Storage & upstream cleanup:**
  - Serializes canonical JSON and rendered `.md` transcript, hashes with SHA-256, and stores both
    in `ObjectStore` (`src/adapters/storage/mod.rs`) scoped strictly to `(company_id,
    meeting_session_id)`.
  - Calls `MeetingBotProvider::delete_provider_media` immediately after durable commit to
    `ObjectStore` (minimizing third-party retention of sensitive customer calls).
  - Never stores raw audio unless `company_meeting_settings.allow_audio_retention = true`.

**Focused checks:** `meeting_transcript_store_` database-backed tests verifying SHA-256 integrity,
Unicode sanitization, refusal of oversized payloads, and upstream provider media purge after commit.

## Batch 03B — Quiet-context thread ingestion and `meeting.completed` workflow trigger

Wire completed transcripts into OpenBots' existing conversation and workflow engines:

- **Canonical thread ingestion (zero duplicate storage):**
  - When `visibility == 'channel_shared'` (or later promoted via Step 04's **Share with Desk/Room**
    action), commits one canonical message into the target Desk/Room thread carrying:
    - Structured summary header (title, duration, speaker list, link to transcript viewer)
    - Transcript `.md` attached as a standard thread attachment (`ObjectStore` key + SHA-256)
    - Marked as quiet/context-only by default when no `meeting.completed` binding is attached, so
      it enriches `context.history` for future questions (*"What did we decide on pricing?"*)
      without triggering unintended email replies.
- **Deterministic `meeting.completed` workflow trigger:**
  - Extends `WorkflowTriggerKind` (Plan 07) with `MeetingCompleted` on channel workflow bindings,
    admitting a run via `TriggerAdmissionService` with typed input:
    `{ meeting_session_id, title, platform, duration_seconds, speakers, transcript_attachment_ref,
    transcript_excerpt }`.
  - Ship one reference sample workflow (`samples/meeting-followup-review.json`) demonstrating the
    end-to-end business loop: read transcript -> `agent.run` extracts structured action items &
    follow-up draft -> optional CRM note via Plan 05 -> `decision.human` approval gate before any
    customer email is sent.

**Focused checks:** `meeting_workflow_handoff_` database-backed tests verifying:
- Quiet ingestion makes the transcript readable via `context.history` without sending unsolicited
  outbound replies.
- A channel with a `meeting.completed` workflow binding admits exactly one run (idempotent against
  duplicate provider webhooks) and compiles/passes the shipped sample workflow in offline sample
  tests.
