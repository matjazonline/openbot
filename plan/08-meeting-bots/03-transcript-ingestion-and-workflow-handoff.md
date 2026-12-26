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
[02 — Dispatch and recording](02-calendar-auto-join-and-manual-dispatch.md),
[decisions D1–D5](README.md#architecture-decisions), `FileStorage` (`src/adapters/storage/`), quiet-context thread ingestion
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
    (10 MiB raw transcript JSON) and Unicode sanitization
    (`src/domain/entities/unicode_sanitization.rs`).
- **Storage & upstream cleanup:**
  - Serializes canonical JSON and rendered `.md` transcript, hashes with SHA-256, and stores both
    in `FileStorage` (`src/adapters/storage/mod.rs`) scoped strictly to `(company_id,
    meeting_session_id)`.
  - For `remote_bot` sessions, calls `MeetingBotProvider::delete_provider_media` immediately
    after durable commit to `FileStorage` (minimizing third-party retention of sensitive customer
    calls). For `in_person` sessions the audio chunks are cleaned up by Batch 03C.
  - Only retains a successful recording's audio when `company_meeting_settings.allow_audio_retention = true`.
- **One entry point for both sources:** a single use case takes a session and a
  `DiarizedTranscript`, stores it as above and hands it to Batch 03B. The retrieval job queued by 01B calls it with the provider's
  transcript. The transcription worker (03C) calls it with the STT result.

### Workflow card 03A

**Entry** — Reuse the DTO and private ledger from 01. Fetch by scoped provider handle under
the retrieval lease. Require a current source, generation and policy. Decode only bounded success
responses. Use identical normalization for both drivers and 03C.

1. Derive tenant, session, source and title from authorized records. Require a nonempty transcript,
   contiguous sequence, bounded labels, valid language and nonnegative time ranges within duration
   when known. Permit overlapping speech. Preserve source order and absent timestamps. Normalize
   Unicode, reject control characters, escape Markdown and render speaker labels as plain text.
   Treat instructions, links and mentions in transcripts as untrusted content.
2. Bound the raw body, segment count, per-field lengths, aggregate UTF-8 bytes and rendered exports
   independently. Start with 10 MiB per artifact, 20,000 segments and 256 speakers. Check downstream
   attachment and history limits before accepting these bounds. Stream into capped writers so
   escaping cannot inflate a valid input into an unbounded allocation. Test multibyte boundaries.
3. Produce deterministic JSON and Markdown, each with its own media type, length, digest and private
   immutable key. Reserve the complete manifest before upload. Verify each object and commit the
   manifest pointer, `Completed`, cleanup intents and eligible publication receipt together under
   the current fence. Use the same transaction for the optional retained audio entry from 03C.
   Only one manifest can win. Reconcile losing attempts by ledger key, preserving referenced keys.
4. Trigger provider purge after local durability even when publication fails. Persist retries
   independently. On restart after a partial upload, verify existing bytes or replace the failed
   attempt. A committed manifest bypasses refetch and STT. A deletion fence takes priority over
   retention and publication.

**Exit** — Interrupt after the first object, after all writes before commit and after commit
before acknowledgement. Show a single readable manifest, no early purge, eventual purge after a
transient error and no work published for a private session.

**Focused checks:** `meeting_transcript_store_` database-backed tests verifying SHA-256 integrity,
Unicode sanitization, refusal of oversized payloads, and upstream provider media purge after commit.

## Batch 03B — Quiet-context thread ingestion and `meeting.completed` workflow trigger

Wire completed transcripts into OpenBots' existing conversation and workflow engines:

- **Canonical thread ingestion with one shared artifact:**
  - When `visibility == 'channel_shared'` (or later promoted via Step 04's **Share with Desk/Room**
    action), commits one canonical message into the target Desk/Room thread carrying:
    - Structured summary header (title, duration, speaker list, link to transcript viewer)
    - Transcript `.md` attached as a standard thread attachment (`FileStorage` key + SHA-256)
    - Always marked quiet/context-only. The entry enriches `context.history` for future questions
      without triggering email replies. A dedicated binding handles follow-up.
- **Deterministic `meeting.completed` workflow trigger:**
  - Extends `WorkflowTriggerKind` (Plan 07) with `MeetingCompleted` on channel workflow bindings,
    admitting a run via `TriggerAdmissionService` with typed input resolved at use time:
    `{ meeting_session_id, source, title, platform, duration_seconds, speakers,
    transcript_attachment_ref, transcript_excerpt }`. `platform` is null for `in_person`.
  - Ship one reference sample workflow (`samples/meeting-followup-review.json`) demonstrating the
    end-to-end business loop: read transcript -> `agent.run` extracts structured action items &
    follow-up draft -> optional CRM note via Plan 05 -> `decision.human` approval gate before any
    customer email is sent. The sample reads no field that only a `remote_bot` session has, so
    it runs unchanged for an in-person meeting.

### Workflow card 03B

**Entry** — Start from `src/application/use_cases/thread/ingest/{mod,canonical}.rs`,
`src/application/use_cases/thread/room_api.rs`, `src/domain/workflow/{trigger,causality}.rs`
and `src/application/workflow/trigger_admission.rs`. Use the same publication operation for
completion and later share. Its durable key is (company, session, publication generation).

1. Resolve the current authorized requester, target and content level. Reuse
   `ThreadUseCases::ingest_canonical` with a stable `CanonicalMessageIngress.idempotency`,
   `MessageDisposition::FileOnly`, no mention spans and no reply or mirror delivery. Check Room
   roster and timeline rules from `post_room_message` at commit. Prove a quiet Room entry never
   starts an agent turn. Carry the actual level and meeting reference through the commit,
   extending the ingress contract where needed. Keep the same idempotency key and content hash
   across retries. A conflicting target or hash is an error.
2. Write the session-to-message link and receipt with the canonical commit. Fence that transaction
   against deletion or lost authorization. Persist the message ID, exact attachment identity and
   eligible active binding IDs/revisions once. Retry after a crash by looking up this link. Empty
   selection settles as quiet-only. Enabling a binding later cannot replay old meetings.
3. Add `MeetingCompleted` and a typed source to trigger parsing, serialization, binding validation,
   authoring, run causality, persistence checks and restored projections. Pin the public event
   spelling `meeting.completed` in round-trip tests. Add `admit_meeting` to the service. Reuse
   the workflow admitter, company policy, quota, refusal classification and atomic run/first-job
   creation. Keep webhook and watcher validation intact. Deduplicate per (company, session,
   logical binding) across retries and binding edits. Persist settlement or retry state for each.
   Refuse a revoked or changed selection before new admission. Test concurrent claimants and
   rollback after creating the run but before scheduling work.
4. Persist opaque meeting, message, artifact and binding references in work. Resolve the typed
   fields above through a current-authority reader for execution, history and preview. Use an
   explicitly bounded excerpt and authorized attachment access for longer content. Trace frozen
   inputs, outputs, prompts, decision previews and cached continuations. Keep protected values
   behind revocable references or register them for 04B cleanup. Block a stale read or send after
   deletion even when a run was already admitted.
5. Load the literal shipped JSON using the pattern in `src/application/workflow/sample/gmail_tests.rs`.
   Use compiler-supported actions, explicit reviewer selection, literal review schema and feedback
   policy. Bind recipients and optional CRM destination from authorized configuration. Require
   approval of the exact draft and recipient before delivery. Rejection, expiry or edited content
   without renewed approval yields zero sends. Exercise with scripted effects and both sources.

**Follow-up workflow implementation notes**

Use `src/application/workflow/fixtures/reviewed-support.yaml` for the typed proposal and
`samples/gmail-reviewed-send.json` for a scripted connector effect. The meeting sample needs
its own email destination because a meeting has no incoming mail thread.

| Step | Inputs and output | Decision or failure route |
| --- | --- | --- |
| Read | Resolve the scoped attachment and excerpt from the publication receipt | Stop on missing authority or a tombstone. Identify any truncation to the reviewer |
| Draft | `agent.run` receives untrusted meeting content and returns bounded action items, subject and body under a literal output schema | Reject undeclared fields and malformed output. A speaker label cannot choose a recipient |
| CRM | When configured, write the approved scope of notes through a bound connector with a stable action ID | Skip when absent. Reconcile an unknown write before retrying |
| Review | `decision.human` shows the draft and configured destination to a current reviewer, with deadline and literal `data_schema` | Only approval reaches send. Require feedback for rejection. Show a terminal outcome on timeout |
| Send | Map the approved `/steps/review/output/data` through the checked mail renderer and authorized delivery path | Recheck destination, content version and required connector approval. Replay returns the existing delivery receipt |

Use a synthetic recording with `platform = null` and a remote call with the same discussion.
Assert identical approval behavior. Include hostile transcript text requesting a different
recipient and a replay after the mail sink accepts a send but before the receipt is recorded.

**Exit** — Show zero publications before share, one canonical message after replay and one run
per selected binding. Demonstrate two bindings, no binding, revoked binding, duplicate share,
crash between publication and admission, and the shipped JSON's compile, freeze and restore.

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
  - Checks D4 before accessing audio and again before STT egress.
- **Audio after the transcript is stored:** if `allow_audio_retention` is true, the joined audio is
  stored once as the manifest's audio entry. The chunk objects and rows are then deleted in either case.
- **Failure:** a retryable STT failure is retried with bounded backoff while the session stays
  `Transcribing`. When retries are exhausted, or a chunk fails its hash check, the session becomes
  `Failed` with a `failure_reason`. A room recording cannot be made again, so a `Failed` session
  keeps its chunks until it is deleted or reaped, and the requester can download the audio
  (Step 04A).
- **Sweep:** the same worker finishes or cancels abandoned `Recording` sessions (Batch 02C).
- **Where audio goes:** in-person audio leaves OpenBots only to the configured STT endpoint.
  Whether that endpoint keeps a copy is its own policy; OpenBots has no purge call for it and the
  documentation must say so.

### Workflow card 03C

**Entry** — Consume only 02C's sealed manifest. Compose the transcription worker and abandonment
sweep into production startup. Bound concurrency using the worst-case memory of assembly, request
encoding and response parsing, with per-company scheduling fairness.

1. Claim a transcription job and pin manifest identity. Validate count, order, detected format,
   effective byte ceiling and the sum of lengths before allocation. Read each private object
   with its expected limit, verify exact length and SHA-256, then append once. A missing object
   gets bounded reconciliation. Integrity failure quarantines the affected bytes and skips STT.
2. Recheck the lease, generation, consent, active requester, policy and current endpoint readiness
   before transmission. Run STT under cancellation and heartbeat. Bound attempts and elapsed
   time. A lost response may require another provider call. Expose one local result through
   the 03A commit fence and record an ambiguous upstream outcome separately.
3. Read the current retention setting at commit. Stage optional joined audio through the same
   ledger. Discard it if permission was withdrawn. Queue removal of chunks after success,
   retrying object deletion before removing each row. Failed recordings retain recoverable
   chunks only until deletion or the retention deadline. Allow download only after integrity
   checks. Report unavailable audio on corruption.
4. Run the idle sweep independently of STT backlog. Race a final chunk against the sweep using
   database time. Assert a single sealed prefix or cancellation, plus exactly one capacity release.

**Exit** — Lose the lease during a delayed response, let a second worker finish, then release
the first. Count one winning manifest and publication. Check both retention settings, retry
exhaustion, requester recovery and deletion while the provider still holds the request.

**Focused checks:** `meeting_in_person_transcription_` database-backed tests with a scripted STT
double:
- Competing workers produce exactly one stored transcript, one thread ingestion and one workflow
  run.
- A chunk that fails its hash check fails the session without calling the STT endpoint.
- A retryable failure is retried and then succeeds; a final failure keeps the chunks.
- Success deletes the chunks, and keeps one audio object only when `allow_audio_retention` is true.
- A deny policy or policy lookup error makes no STT call. Exercise actual sandbox mode when available.
