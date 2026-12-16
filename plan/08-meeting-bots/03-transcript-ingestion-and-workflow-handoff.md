# 03 — Transcript Ingestion and Workflow Handoff

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Convert raw provider transcripts, and speech-to-text results for in-person recordings, into
normalized, speaker-labeled OpenBots artifacts stored in `FileStorage`, ingest them cleanly into
the target Desk or Room thread (leveraging OpenBots' existing quiet/context-only ingestion), and
admit deterministic post-meeting workflows through `TriggerAdmissionService`.

Depends on [01 — Meeting bot contracts, consent, and provider port](01-meeting-bot-contracts-consent-and-provider-port.md),
existing `FileStorage` (`src/adapters/storage/`), quiet-context thread ingestion
(`src/application/use_cases/thread/`), and
[plan/.archive/07-external-event-triggers](../.archive/07-external-event-triggers/01-unified-trigger-contracts-and-admission-spine.md).

## Batch 03A — Diarized transcript normalization and `FileStorage` custody

Create `src/application/meetings/transcript.rs`:

- **Canonical `DiarizedTranscript` schema (JSON + readable Markdown rendering):**
  - Metadata: `meeting_session_id`, `source`, `platform` (absent for `in_person`), `title`,
    `started_at`, `ended_at`, `duration_seconds`, `language`,
    `speakers: Vec<TranscriptSpeakerLabel>` (provenance-only labels, never auto-linked to internal
    `Principal` IDs).
  - Bounded `segments`: `(seq, start_ms, end_ms, speaker_label, text)` with strict total byte cap
    (e.g., 10 MiB raw transcript JSON) and Unicode sanitization
    (`src/domain/entities/unicode_sanitization.rs`).
- **Storage & upstream cleanup:**
  - Serializes canonical JSON and rendered `.md` transcript, hashes with SHA-256, and stores both
    in `FileStorage` (`src/adapters/storage/mod.rs`) scoped strictly to `(company_id,
    meeting_session_id)`.
  - For `remote_bot` sessions, calls `MeetingBotProvider::delete_provider_media` immediately
    after durable commit to `FileStorage` (minimizing third-party retention of sensitive customer
    calls). For `in_person` sessions the audio chunks are cleaned up by Batch 03C.
  - Never stores raw audio unless `company_meeting_settings.allow_audio_retention = true`.
- **One entry point for both sources:** a single use case takes a session and a
  `DiarizedTranscript`, stores it as above and hands it to Batch 03B. The webhook worker
  (Batch 01B) calls it with the provider's transcript; the transcription worker (Batch 03C) calls
  it with the STT result.

**Focused checks:** `meeting_transcript_store_` database-backed tests verifying SHA-256 integrity,
Unicode sanitization, refusal of oversized payloads, and upstream provider media purge after commit.

## Batch 03B — Quiet-context thread ingestion and `meeting.completed` workflow trigger

Wire completed transcripts into OpenBots' existing conversation and workflow engines:

- **Canonical thread ingestion (zero duplicate storage):**
  - When `visibility == 'channel_shared'` (or later promoted via Step 04's **Share with Desk/Room**
    action), commits one canonical message into the target Desk/Room thread carrying:
    - Structured summary header (title, duration, speaker list, link to transcript viewer)
    - Transcript `.md` attached as a standard thread attachment (`FileStorage` key + SHA-256)
    - Marked as quiet/context-only by default when no `meeting.completed` binding is attached, so
      it enriches `context.history` for future questions (*"What did we decide on pricing?"*)
      without triggering unintended email replies.
- **Deterministic `meeting.completed` workflow trigger:**
  - Extends `WorkflowTriggerKind` (Plan 07) with `MeetingCompleted` on channel workflow bindings,
    admitting a run via `TriggerAdmissionService` with typed input:
    `{ meeting_session_id, source, title, platform, duration_seconds, speakers,
    transcript_attachment_ref, transcript_excerpt }`. `platform` is null for `in_person`.
  - Ship one reference sample workflow (`samples/meeting-followup-review.json`) demonstrating the
    end-to-end business loop: read transcript -> `agent.run` extracts structured action items &
    follow-up draft -> optional CRM note via Plan 05 -> `decision.human` approval gate before any
    customer email is sent. The sample reads no field that only a `remote_bot` session has, so
    it runs unchanged for an in-person meeting.

**Focused checks:** `meeting_workflow_handoff_` database-backed tests verifying:
- Quiet ingestion makes the transcript readable via `context.history` without sending unsolicited
  outbound replies.
- A channel with a `meeting.completed` workflow binding admits exactly one run (idempotent against
  duplicate provider webhooks) and compiles/passes the shipped sample workflow in offline sample
  tests.
- An `in_person` transcript, with `platform` null and a single `Unattributed` speaker, ingests and
  admits the same run.

## Batch 03C — In-person transcription worker

Create `src/application/meetings/transcription.rs`. Depends on Batches 01C, 02C, 03A and 03B.

- **Leased `MeetingTranscriptionWorker`:**
  - Claims `in_person` sessions in `Transcribing` under `ExecutionLease`.
  - Reads the chunks in `seq` order with `FileStorage::read_object_bounded`, checks each against
    the SHA-256 in `meeting_audio_chunks`, and joins them into one buffer of at most
    `MAX_IN_PERSON_AUDIO_BYTES`.
  - Calls `SpeechToTextProvider::transcribe` and passes the result to the Batch 03A entry point,
    which stores the transcript and ingests it (Batch 03B).
  - Skips sandbox companies per Plan 01, as dispatch does, because the STT call is egress.
- **Audio after the transcript is stored:** if `allow_audio_retention` is true, the joined audio is
  stored once at `audio_object_key`. The chunk objects and rows are then deleted in either case.
- **Failure:** a retryable STT failure is retried with bounded backoff while the session stays
  `Transcribing`. When retries are exhausted, or a chunk fails its hash check, the session becomes
  `Failed` with a `failure_reason`. A room recording cannot be made again, so a `Failed` session
  keeps its chunks until it is deleted or reaped, and the requester can download the audio
  (Step 04A).
- **Sweep:** the same worker finishes or cancels abandoned `Recording` sessions (Batch 02C).
- **Where audio goes:** in-person audio leaves OpenBots only to the configured STT endpoint.
  Whether that endpoint keeps a copy is its own policy; OpenBots has no purge call for it and the
  documentation must say so.

**Focused checks:** `meeting_in_person_transcription_` database-backed tests with a scripted STT
double:
- Competing workers produce exactly one stored transcript, one thread ingestion and one workflow
  run.
- A chunk that fails its hash check fails the session without calling the STT endpoint.
- A retryable failure is retried and then succeeds; a final failure keeps the chunks.
- Success deletes the chunks, and keeps one audio object only when `allow_audio_retention` is true.
- A sandbox company's session makes no STT call.
