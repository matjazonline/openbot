# 08 — Meeting Bots (Zoom, Google Meet, Microsoft Teams Auto-Join & Transcripts)

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed implementation plan, 2026-12-06 (honorable mention feature). Nothing in this plan
is implemented.

Allow authorized OpenBots users and opt-in calendar rules to dispatch a visible, clearly identified
**Meeting Bot** into **Zoom**, **Google Meet**, and **Microsoft Teams** calls, capture a
**speaker-labeled transcript**, ingest it directly into a company Desk or Room thread (reusing
OpenBots' quiet/context-only ingestion and `ObjectStore` attachment security), and optionally fire
a deterministic post-meeting workflow (e.g., extract action items -> update CRM via Plan 05 ->
draft customer follow-up email -> park for `decision.human` approval).

### Architectural strategy: isolate media capture behind `MeetingBotProvider`, reuse OpenBots' thread, storage, and trigger spines

Audio capture, WebRTC/Zoom/Meet/Teams media joining, and diarized speech-to-text are heavy,
failure-prone media workloads that must **never** bloat or destabilize OpenBots' deterministic Rust
workflow server. This plan keeps the Rust core thin, auditable, and provider-agnostic by isolating
call attendance behind a pluggable **`MeetingBotProvider` port**:

```text
Dispatch Sources
  ├── Manual "Join meeting" (Desk / Room UI or chat command)
  └── Opt-in Calendar Sync (Google Calendar / Outlook via Plan 05 LocalIntegrationGateway)
         │
         ▼ (strict consent + platform URL allowlist + company quota check)
  MeetingBotService (src/application/meetings/)
    ├── MeetingBotProvider port
    │     ├── Managed API Driver (e.g., Recall.ai / Attendee-compatible REST + signed webhook)
    │     └── Self-Hosted Capture Worker Driver (isolated headless-browser + Whisper/Deepgram STT container)
    ├── Provider status/transcript webhooks -> existing InboundEventInbox (fenced, signed, idempotent)
    ├── ObjectStore (src/adapters/storage/) -> encrypted/scoped speaker-labeled transcript & optional audio
    ├── Canonical Thread / Quiet-Context Ingestion -> target Desk or Room (respects access_level)
    └── TriggerAdmissionService (Plan 07) -> meeting.completed workflow run (CRM sync + approval-gated follow-up)
```

### Integration with existing OpenBots code

- **Reuses Quiet/Context-Only Thread Ingestion (`src/application/use_cases/thread/`):** OpenBots
  already explicitly supports ingesting call transcripts into thread history without unwanted
  auto-replies (`README.md` §3.8). Completed meeting transcripts land natively as structured
  canonical messages + searchable transcript attachments readable via `context.history`.
- **Reuses `ObjectStore` (`src/adapters/storage/`):** Raw diarized transcript JSON, Markdown/TXT
  exports, and optional audio blobs are hashed and stored under strict company/channel
  `access_level` enforcement (matching `ui_attachments.rs` and `knowledge` view guards).
- **Reuses `InboundEventInbox` & `TriggerAdmissionService` (Plan 07):** Provider lifecycle updates
  (`waiting_room`, `in_call`, `done`, `failed`) and transcript-ready callbacks enter through
  signed, idempotent durable webhooks and admit deterministic post-meeting workflows.
- **Reuses `LocalIntegrationGateway` OAuth manifests (Plan 05):** Calendar auto-join reuses
  `google_calendar` and `microsoft_outlook` vault grants rather than introducing a separate
  calendar OAuth stack.
- **Reuses `AuditLogPort` (Plan 04) & Memory/Knowledge Retention:** Every join, leave, transcript
  share, and deletion emits an audit event, and deleting a meeting cascades cleanly across
  `ObjectStore`, thread attachments, and memory tombstones.

## Non-negotiable invariants

1. **Consent-first, visible participation only.** Bots join with a clear display name (e.g.,
   *"Acme Ops Assistant (OpenBots)"*), respect waiting rooms and host capture permissions, and
   auto-leave immediately when the call empties or an authorized user clicks **Leave meeting**.
   Stealth/hidden recording is never supported.
2. **Closed meeting-URL allowlist.** Join URLs are validated strictly against allowlisted HTTPS
   hosts (`zoom.us`, `*.zoom.us`, `meet.google.com`, `teams.microsoft.com`, `teams.live.com`)
   before reaching any provider driver, preventing SSRF or arbitrary webpage visits.
3. **Never auto-merge speaker labels into OpenBots identities.** A diarized speaker name like
   `"Sam"` is stored as transcript provenance only—never automatically linked to an internal
   `person` principal or granted authorization.
4. **Access-level & privacy containment.** A meeting session belongs to one `(company_id,
   channel_id)` (or private user scope until explicitly shared with a Desk/Room). Transcripts
   inherit the target channel's `access_level` and cannot be read by lower-level agents or users.
5. **Complete, verifiable deletion cascade.** Deleting a meeting removes its transcript JSON/text
   and audio objects from `ObjectStore`, clears derived transcript chunks, and logs an immutable
   `meeting.deleted` audit event.

## Implementation order

| Step | Deliverable | Depends on |
| --- | --- | --- |
| [01 — Meeting bot contracts, consent, and provider port](01-meeting-bot-contracts-consent-and-provider-port.md) | `MeetingSession` state machine, URL/consent guards, `MeetingBotProvider` port (managed API driver + self-hosted worker contract), signed lifecycle webhooks | Existing `InboundEventInbox`, `guarded_http`, `ObjectStore` |
| [02 — Calendar auto-join and manual dispatch](02-calendar-auto-join-and-manual-dispatch.md) | Manual dispatch from Desk/Room UI & chat, leased opt-in Google Calendar / Microsoft Outlook sync with explicit allowlist rules & pre-join cancellation | 01 and Plan 05 (`google_calendar` / `microsoft_outlook` manifests) |
| [03 — Transcript ingestion and workflow handoff](03-transcript-ingestion-and-workflow-handoff.md) | Speaker-labeled transcript normalization & `ObjectStore` custody, canonical/quiet thread ingestion, deterministic `meeting.completed` workflow trigger & sample follow-up package | 01 and Plan 07 (`TriggerAdmissionService`) |
| [04 — UI, governance, and deletion lifecycle](04-ui-governance-and-deletion-lifecycle.md) | Desk/Room Meetings panel, live join/leave status, searchable speaker-labeled transcript viewer, explicit Share-to-Channel flow, cascading deletion & retention reaper | 01–03 |
| [05 — Integration, verification, and operations](05-integration-verification-and-operations.md) | Consent/URL-allowlist adversarial suite, cross-tenant transcript ACL proofs, webhook replay/fencing races, deletion-cascade test, final full CI gate | 01–04 |

## Verification contract

Each batch specifies focused unit and PostgreSQL-backed tests (including competing-claimant webhook
and calendar-dispatch races). Run focused checks per batch and execute `./scripts/check.sh` once in
Step 05.
