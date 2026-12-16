# 08 — Meeting Bots (Zoom, Google Meet, Microsoft Teams Auto-Join, In-Person Recording & Transcripts)

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed implementation plan, 2026-12-06 (honorable mention feature); revised 2026-12-16 to
add in-person recording. Nothing in this plan is implemented.

Allow authorized OpenBots users and opt-in calendar rules to dispatch a visible, clearly identified
**Meeting Bot** into **Zoom**, **Google Meet**, and **Microsoft Teams** calls, capture a
**speaker-labeled transcript**, ingest it directly into a company Desk or Room thread (reusing
OpenBots' quiet/context-only ingestion and `FileStorage` attachment security), and optionally fire
a deterministic post-meeting workflow (e.g., extract action items -> update CRM via Plan 05 ->
draft customer follow-up email -> park for `decision.human` approval).

The same transcript pipeline also serves **in-person meetings**, which have no call to join. An
authorized user records the room from `/ui` on a laptop or phone, or uploads an audio file recorded
elsewhere. OpenBots sends that audio to a configured speech-to-text (STT) endpoint, and the
resulting transcript follows the identical custody, ingestion, workflow, sharing and deletion path.
A session's `source` (`remote_bot` or `in_person`) decides only how the transcript is obtained;
everything after that is shared.

### Architectural strategy: isolate media capture behind `MeetingBotProvider`, reuse OpenBots' thread, storage, and trigger spines

Audio capture, WebRTC/Zoom/Meet/Teams media joining, and diarized speech-to-text are heavy,
failure-prone media workloads that must **never** bloat or destabilize OpenBots' deterministic Rust
workflow server. This plan keeps the Rust core thin, auditable, and provider-agnostic by isolating
call attendance behind a pluggable **`MeetingBotProvider` port**:

```text
Capture Sources
  ├── remote_bot: Manual "Join meeting" (Desk / Room UI or chat command)
  ├── remote_bot: Opt-in Calendar Sync (Google Calendar / Outlook via Plan 05 LocalIntegrationGateway)
  └── in_person:  "Record meeting" in /ui (browser microphone, or an uploaded audio file)
         │
         ▼ (strict consent + company quota check; remote_bot also passes the platform URL allowlist)
  MeetingBotService (src/application/meetings/)
    ├── MeetingBotProvider port (remote_bot: join the call, return a finished transcript)
    │     ├── Managed API Driver (e.g., Recall.ai / Attendee-compatible REST + signed webhook)
    │     └── Self-Hosted Capture Worker Driver (isolated headless-browser + Whisper/Deepgram STT container)
    ├── SpeechToTextProvider port (in_person: bounded audio chunks in FileStorage -> transcript)
    │     └── Transcription Endpoint Driver (operator-configured; may be a self-hosted Whisper server)
    ├── Provider status/transcript webhooks -> existing InboundEventInbox (fenced, signed, idempotent)
    ├── FileStorage (src/adapters/storage/) -> encrypted/scoped speaker-labeled transcript & optional audio
    ├── Canonical Thread / Quiet-Context Ingestion -> target Desk or Room (respects access_level)
    └── TriggerAdmissionService (Plan 07) -> meeting.completed workflow run (CRM sync + approval-gated follow-up)
```

In-person recording keeps the same rule about media work. The Rust server only accepts bounded
audio chunks, stores them, and forwards them; decoding, speaker separation and speech-to-text
happen at the STT endpoint.

### Integration with existing OpenBots code

- **Reuses Quiet/Context-Only Thread Ingestion (`src/application/use_cases/thread/`):** OpenBots
  already explicitly supports ingesting call transcripts into thread history without unwanted
  auto-replies (`README.md` §3.8). Completed meeting transcripts land natively as structured
  canonical messages + searchable transcript attachments readable via `context.history`.
- **Reuses `FileStorage` (`src/adapters/storage/`):** Raw diarized transcript JSON, Markdown/TXT
  exports, and optional audio blobs are hashed and stored under strict company/channel
  `access_level` enforcement (matching `ui_attachments.rs` and `knowledge` view guards). In-person
  audio chunks use the same storage. `FileStorage` has no delete method today; Step 04B adds one,
  because the deletion cascade needs it.
- **Reuses `InboundEventInbox` & `TriggerAdmissionService` (Plan 07):** Provider lifecycle updates
  (`waiting_room`, `in_call`, `done`, `failed`) and transcript-ready callbacks enter through
  signed, idempotent durable webhooks and admit deterministic post-meeting workflows.
- **Reuses `LocalIntegrationGateway` OAuth manifests (Plan 05):** Calendar auto-join reuses
  `google_calendar` and `microsoft_outlook` vault grants rather than introducing a separate
  calendar OAuth stack.
- **Reuses `AuditLogPort` (Plan 04) & Memory/Knowledge Retention:** Every join, leave, transcript
  share, and deletion emits an audit event, and deleting a meeting cascades cleanly across
  `FileStorage`, thread attachments, and memory tombstones.

## Non-negotiable invariants

1. **Consent-first, visible recording only.** Remote bots join with a clear display name (e.g.,
   *"Acme Ops Assistant (OpenBots)"*), respect waiting rooms and host capture permissions, and
   auto-leave immediately when the call empties or an authorized user clicks **Leave meeting**.
   In-person recording starts only after the recorder confirms that everyone present has been told
   and has agreed, shows a recording indicator on the recording device for the whole session, and
   stops when the recorder clicks **Stop** or a cap is reached. Stealth/hidden recording is never
   supported. OpenBots records the recorder's confirmation; it cannot verify it, and no UI text or
   documentation may claim that it does.
2. **Closed meeting-URL allowlist.** Join URLs are validated strictly against allowlisted HTTPS
   hosts (`zoom.us`, `*.zoom.us`, `meet.google.com`, `teams.microsoft.com`, `teams.live.com`)
   before reaching any provider driver, preventing SSRF or arbitrary webpage visits. An
   `in_person` session carries no URL at all.
3. **Never auto-merge speaker labels into OpenBots identities.** A diarized speaker name like
   `"Sam"` is stored as transcript provenance only—never automatically linked to an internal
   `person` principal or granted authorization.
4. **Access-level & privacy containment.** A meeting session belongs to one `(company_id,
   channel_id)` (or private user scope until explicitly shared with a Desk/Room). Transcripts
   inherit the target channel's `access_level` and cannot be read by lower-level agents or users.
5. **Complete, verifiable deletion cascade.** Deleting a meeting removes its transcript JSON/text
   and audio objects (including in-person audio chunks not yet transcribed) from `FileStorage`,
   clears derived transcript chunks, and logs an immutable `meeting.deleted` audit event.
6. **In-person audio is bounded and goes to one place.** Audio is accepted only from the session's
   requester, in size-limited chunks, up to a fixed per-session cap. It leaves OpenBots only to the
   operator-configured STT endpoint, and is deleted once the transcript is stored unless the
   company allows audio retention.

## Implementation order

| Step | Deliverable | Depends on |
| --- | --- | --- |
| [01 — Meeting bot contracts, consent, and provider port](01-meeting-bot-contracts-consent-and-provider-port.md) | `MeetingSession` state machine with a `source` (`remote_bot` / `in_person`), URL/consent guards, `MeetingBotProvider` port (managed API driver + self-hosted worker contract), signed lifecycle webhooks, `SpeechToTextProvider` port and transcription endpoint driver | Existing `InboundEventInbox`, `guarded_http`, `FileStorage` |
| [02 — Calendar auto-join, manual dispatch, and in-person recording](02-calendar-auto-join-and-manual-dispatch.md) | Manual dispatch from Desk/Room UI & chat, leased opt-in Google Calendar / Microsoft Outlook sync with explicit allowlist rules & pre-join cancellation, in-person recording and audio upload in bounded chunks | 01 and Plan 05 (`google_calendar` / `microsoft_outlook` manifests) |
| [03 — Transcript ingestion and workflow handoff](03-transcript-ingestion-and-workflow-handoff.md) | Speaker-labeled transcript normalization & `FileStorage` custody, canonical/quiet thread ingestion, deterministic `meeting.completed` workflow trigger & sample follow-up package, leased in-person transcription worker | 01, 02 (Batch 02C, for the in-person worker) and Plan 07 (`TriggerAdmissionService`) |
| [04 — UI, governance, and deletion lifecycle](04-ui-governance-and-deletion-lifecycle.md) | Desk/Room Meetings panel, live join/leave and recording status, in-person recorder page, searchable speaker-labeled transcript viewer, explicit Share-to-Channel flow, cascading deletion (adds `FileStorage` delete) & retention reaper | 01–03 |
| [05 — Integration, verification, and operations](05-integration-verification-and-operations.md) | Consent/URL-allowlist adversarial suite, cross-tenant transcript ACL proofs, webhook replay/fencing races, in-person chunk-upload and transcription races, deletion-cascade test, final full CI gate | 01–04 |

## Verification contract

Each batch specifies focused unit and PostgreSQL-backed tests (including competing-claimant
webhook, calendar-dispatch, chunk-upload and transcription races). Run focused checks per batch
and execute `./scripts/check.sh` once in Step 05.
