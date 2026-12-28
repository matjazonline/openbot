# 08 — Meeting Bots (Zoom, Google Meet, Microsoft Teams Auto-Join, In-Person Recording & Transcripts)

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Proposed on 2026-12-06. Revised on 2026-12-16 for in-person recording and on 2026-12-20
for implementation by Sol 6.2. Cards 01A–04B passed phase review. Cards 05A–05B add the
integrated capture-to-approval journeys, production activation and shutdown checks and operator
guidance. See the [final integration task](phases/p05/docs/TASK.md) for targeted verification,
review status and local fixture limits. The architectural observations below retain `b86bcd6f`
as their planning baseline. Scripted provider checks establish the tested wire contracts.
Live bot visibility, platform admission and physical departure require deployment-specific
verification.

Allow authorized OpenBots users and opt-in calendar rules to dispatch a visible, clearly identified
**Meeting Bot** into **Zoom**, **Google Meet**, and **Microsoft Teams** calls, capture a
**speaker-labeled transcript**, ingest it directly into a company Desk or Room thread (using
quiet ingestion and private attachment storage), and optionally fire
a deterministic post-meeting workflow (e.g., extract action items -> update CRM via Plan 05 ->
draft customer follow-up email -> park for `decision.human` approval).

The same transcript pipeline also serves **in-person meetings**, which have no call to join. An
authorized user records the room from `/ui` on a laptop or phone, or uploads an audio file recorded
elsewhere. OpenBots sends that audio to a configured speech-to-text (STT) endpoint, and the
resulting transcript follows the identical custody, ingestion, workflow, sharing and deletion path.
The session's `source` (`remote_bot` or `in_person`) determines capture and source cleanup.
Both sources use the same publication and access rules.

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
    │     ├── Managed API Driver (one verified provider contract + authenticated callback)
    │     └── Self-Hosted Capture Worker Driver (isolated headless-browser + Whisper/Deepgram STT container)
    ├── SpeechToTextProvider port (in_person: bounded audio chunks in FileStorage -> transcript)
    │     └── Transcription Endpoint Driver (operator-configured; may be a self-hosted Whisper server)
    ├── Authenticated status and readiness callbacks -> durable meeting inbox (01B)
    ├── FileStorage (src/adapters/storage/) -> private speaker-labeled transcript & optional audio
    ├── Canonical Thread / Quiet-Context Ingestion -> target Desk or Room (checks current readership and content level)
    └── TriggerAdmissionService (Plan 07) -> meeting.completed workflow run (CRM sync + approval-gated follow-up)
```

In-person recording keeps the same rule about media work. The Rust server only accepts bounded
audio chunks, stores them, and forwards them. Decoding, speaker separation and speech-to-text
happen at the STT endpoint.

## Sol 6.2 execution guide

Start with the selected phase, its predecessor's handoff and the decisions below. The numbered
batch states the deliverable. Its workflow card gives implementation order, failure cases and
exit evidence. Read the focused checks together with the [verification matrix](05-integration-verification-and-operations.md#focused-verification-matrix).
A filter names a test family to implement unless marked existing. A green run with zero matches
leaves that card open.

| Phase | Cards in execution order | Handoff to the next phase |
| --- | --- | --- |
| 01 | [01A](01-meeting-bot-contracts-consent-and-provider-port.md#workflow-card-01a) · [01B](01-meeting-bot-contracts-consent-and-provider-port.md#workflow-card-01b) · [01C](01-meeting-bot-contracts-consent-and-provider-port.md#workflow-card-01c) | Migrated invariants, private object deletion, provider contracts and recorded wire fixtures |
| 02 | [02A](02-calendar-auto-join-and-manual-dispatch.md#workflow-card-02a) · [02B](02-calendar-auto-join-and-manual-dispatch.md#workflow-card-02b) · [02C](02-calendar-auto-join-and-manual-dispatch.md#workflow-card-02c) | Reproducible manual, calendar and recording sessions ready for transcript work |
| 03 | [03A](03-transcript-ingestion-and-workflow-handoff.md#workflow-card-03a) · [03B](03-transcript-ingestion-and-workflow-handoff.md#workflow-card-03b) · [03C](03-transcript-ingestion-and-workflow-handoff.md#workflow-card-03c) | Durable artifacts, one publication per shared session, admission receipts and recovery |
| 04 | [04A](04-ui-governance-and-deletion-lifecycle.md#workflow-card-04a) · [04B](04-ui-governance-and-deletion-lifecycle.md#workflow-card-04b) | Routed UI and API, browser evidence and verified cleanup |
| 05 | [05A](05-integration-verification-and-operations.md#workflow-card-05a) · [05B](05-integration-verification-and-operations.md#workflow-card-05b) | End-to-end evidence, operator guide and full-suite results |

At entry, read applicable `AGENTS.md` files, check the working tree and trace producers, consumers,
test doubles and SQL constraints for the named types. Use `trail callers <symbol> --depth all`
before changing shared contracts. Reconcile any drift with live code. For a changed decision,
record the reason, affected cards and replacement proof before building consumers. When using
the reviewed workflow, carry these IDs into its phase-local task, review and handoff records.

At exit, record card ID, revision, production entry point, changed contracts and IDs transferred
to the next consumer, test commands, counts and results, remaining risks and first unfinished
step. Keep fixture identifiers synthetic. Label missing provider, browser or database evidence
explicitly. A port, a fake-backed test and a reachable production path each need their own evidence.

## Architecture decisions

### D1 — Capture boundaries and production wiring

The two sources share authorization, quota and publication. Keep browser/media libraries and
decoding outside the Rust process. Define typed application ports under `src/application/meetings/`
for providers, private object operations, persistence and policy. Implement them in adapters.
The concrete `FileStorage` lives in `src/adapters/storage/mod.rs`. Bridge it at composition so
the application depends only on the operations it consumes. Add private deletion in 01A because
02C cancellation and 03C cleanup both require it. Phase 04 owns orchestration of full erasure.

Register modules and construct the same services for HTTP, chat and workers via `src/infra/setup.rs`.
Follow `src/infra/setup/workers.rs` and `src/main.rs` through startup, readiness, shutdown and join.
Mount browser/API routes in `src/adapters/http/routes/mod.rs`. Give each worker a bounded poll
fallback, cancellation and a wall-clock deadline. Keep capture disabled by default. Allow activation
only when the selected driver, secrets, private storage, consumers and cleanup are usable.

### D2 — Authorized scope follows the content

Use current company membership, the actual Desk posting/read policy or Room roster and a stored
`AccessLevel`. `channels.access_mode` controls membership/public intake. Classification belongs
to content (`messages.access_level`). Record a level the requester may write, carry it through
attachments, snippets, workflow inputs and derivatives, and check current clearance on release.
Never derive it from a speaker, URL, callback or client claim. Retain the higher restriction on
share. Private sessions have no target and publish nothing. Sharing binds one authorized channel
and an optional existing thread exactly once. Repeating the same share returns its receipt.

### D3 — Durable operations and competing workers

PostgreSQL owns transitions. Update the session, audit fact and next durable work in one transaction.
Use a job per logical operation, keyed by company, session, action and generation. Store IDs only.
Claim due work in bounded batches under row locks with `SKIP LOCKED`. Persist owner, fresh execution
ID, expiry, attempt count and next attempt time. Constrain lease fields as a set. Use the
`ExecutionLease` pattern in `src/application/transport/lease.rs`. Recheck ownership, execution,
unexpired database time, expected state, generation and deletion fence on renewal, commit and failure.
Cancel the actual future on lost ownership. Perform external calls outside transactions.

Keep one stable provider request key across attempts. After a lost acknowledgement look up the
original operation or replay with documented provider idempotency. If neither is possible, mark
the outcome unknown and reconcile before another dispatch. A lease alone cannot prevent a second
external effect. Schedule transient retries with capped backoff and jitter, persist terminal errors
as safe codes and prove a full batch of bad work cannot starve the next eligible row. Cleanup
failures remain visible and redrivable. Use the same logical keys when resuming after restart.

### D4 — Integration boundaries and dependencies

- `InboundEventInbox` takes transport events with exact payloads. The `inbound_events` transport
  constraint covers email, Slack, Teams and WhatsApp. Use a meeting-specific inbox with the same
  claim and fence rules for normalized authenticated facts. Keep call lifecycle events out of chat
  decoding. A Teams meeting and a Teams chat installation have separate identities.
- Reuse the local integration gateway for calendar credentials. Add missing window, recurrence
  and pagination capabilities in 02B. Use a distinct meeting admission method in 03B because
  `TriggerAdmissionService::admit_external` accepts webhooks and change watches only.
- `LiveCompanyExecutionPolicy` currently returns true. Introduce a required meeting egress policy
  consulted at enqueue and immediately before calendar, dispatch, transcript fetch, STT and
  workflow admission. Bind to the authoritative company mode when available. Until then document
  live-only operation and test deny/error policies through composition. Unknown mode or lookup
  failure blocks new effects. Allow authorized leave and purge to drain existing obligations.
- The enterprise audit port is planned. In 01A persist an append-only meeting audit record in
  the transition transaction with company, opaque session ID, actor or worker, action, time,
  outcome and operation key. Restrict writes to the transition owner and exclude payloads and
  secrets. If enterprise audit has landed, use its transactional owner for these facts.
  Verify one event per logical change including join, leave, share and deletion.

### D5 — Completion, publication and erasure

A provider's completion means retrieval can begin. `Completed` means a verified artifact manifest
has committed locally. A separate durable receipt tracks thread publication and each eligible
binding. A failed publication resumes from the manifest. A private completion can publish later
through the same operation. Resolve transcript text from the protected source at use time so
deletion can revoke it. Inventory any persisted copies before enabling a consumer.

Deletion first fences access, new work and late completions. Preserve a cleanup ledger for every
reserved object and outstanding external effect until reconciled. Only mark `Deleted` after the
controlled copies and pending effects have been accounted for as specified in 04B. Explain the
limits of provider deletion, independent downstream records and prior downloads in the UI and
operator guide.

## Non-negotiable invariants

1. **Consent-first, visible recording only.** Remote bots join with a clear display name (e.g.,
   *"Acme Ops Assistant (OpenBots)"*), respect waiting rooms and host capture permissions, and
   auto-leave immediately when the call empties or an authorized user clicks **Leave meeting**.
   In-person recording starts only after the recorder confirms that everyone present has been told
   and has agreed, shows a recording indicator on the recording device for the whole session, and
   stops when the recorder clicks **Stop** or a cap is reached. Stealth/hidden recording is never
   supported. OpenBots records the recorder's confirmation. UI text and documentation must
   explain that OpenBots cannot independently verify consent.
2. **Closed meeting-URL allowlist.** Join URLs are validated strictly against allowlisted HTTPS
   hosts (`zoom.us`, `*.zoom.us`, `meet.google.com`, `teams.microsoft.com`, `teams.live.com`)
   before reaching any provider driver. Require the worker to enforce its own navigation and
   egress restrictions, including redirects. An `in_person` session carries no URL at all.
3. **Never auto-merge speaker labels into OpenBots identities.** A diarized speaker name like
   `"Sam"` is stored as transcript provenance only—never automatically linked to an internal
   `person` principal or granted authorization.
4. **Access-level & privacy containment.** A meeting session belongs to one `(company_id,
   channel_id)` (or private user scope until explicitly shared with a Desk/Room). Transcripts
   retain their content level and require current target access and sufficient clearance.
5. **Complete, verifiable deletion cascade.** Deleting a meeting removes its transcript JSON/text
   and audio objects (including in-person audio chunks not yet transcribed) from `FileStorage`,
   clears derived transcript chunks, and logs an immutable `meeting.deleted` audit event.
6. **In-person audio is bounded and goes to one place.** Audio is accepted only from the session's
   requester, in size-limited chunks, up to a fixed per-session cap. It leaves OpenBots only to the
   operator-configured STT endpoint, and successful transcription starts cleanup unless the
   company allows audio retention. Failed recordings have bounded requester recovery (03C).

## Implementation order

| Step | Deliverable | Depends on |
| --- | --- | --- |
| [01 — Meeting bot contracts, consent, and provider port](01-meeting-bot-contracts-consent-and-provider-port.md) | `MeetingSession` state machine with a `source` (`remote_bot` / `in_person`), URL/consent guards, `MeetingBotProvider` port (managed API driver + self-hosted worker contract), signed lifecycle webhooks, `SpeechToTextProvider` port and transcription endpoint driver | D1–D4, inbox lease pattern, `guarded_http`, `FileStorage` |
| [02 — Calendar auto-join, manual dispatch, and in-person recording](02-calendar-auto-join-and-manual-dispatch.md) | Manual dispatch from Desk/Room UI & chat, leased opt-in Google Calendar / Microsoft Outlook sync with explicit allowlist rules & pre-join cancellation, in-person recording and audio upload in bounded chunks | 01 and Plan 05 (`google_calendar` / `microsoft_outlook` manifests) |
| [03 — Transcript ingestion and workflow handoff](03-transcript-ingestion-and-workflow-handoff.md) | Speaker-labeled transcript normalization & `FileStorage` custody, canonical/quiet thread ingestion, deterministic `meeting.completed` workflow trigger & sample follow-up package, leased in-person transcription worker | 01, 02 (Batch 02C, for the in-person worker) and Plan 07 (`TriggerAdmissionService`) |
| [04 — UI, governance, and deletion lifecycle](04-ui-governance-and-deletion-lifecycle.md) | Desk/Room Meetings panel, live join/leave and recording status, in-person recorder page, searchable speaker-labeled transcript viewer, explicit Share-to-Channel flow, cascading deletion using 01A & retention reaper | 01–03 |
| [05 — Integration, verification, and operations](05-integration-verification-and-operations.md) | Consent/URL-allowlist adversarial suite, cross-tenant transcript ACL proofs, webhook replay/fencing races, in-person chunk-upload and transcription races, deletion-cascade test, final full CI gate | 01–04 |

## Verification contract

Use the [focused commands and journey proofs](05-integration-verification-and-operations.md#focused-verification-matrix)
for each card. Run the full gate once on the integrated implementation in 05B. For this plan-only
revision check links, card coverage, the startup note inventory and whitespace.
