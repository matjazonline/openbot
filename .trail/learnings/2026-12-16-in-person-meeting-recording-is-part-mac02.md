---
title: "In-person meeting recording is part of the meeting bots plan as a second capture source, not a later plan"
author: Mac02
date: 2026-12-16
branch: main
cost: { minutes: 10, tokens: 185435 }
id: l-6269fdb6
scope: repo
status: active
src: agent
touches:
  - plan/08-meeting-bots/01-meeting-bot-contracts-consent-and-provider-port.md
---

## Decided

User, 2026-12-16: recording physical (in-person) meetings is added to the meeting bots plan itself.
A meeting session gets a source, a bot in a remote call or an in-person recording, and the source
decides only how the transcript is obtained. Storage, thread ingestion, the workflow trigger,
sharing, deletion and retention are shared. In-person audio is recorded or uploaded from the
browser in small chunks and turned into a transcript by a speech-to-text endpoint.

Three choices in the revision were made by the assistant and not yet confirmed by the user:
speech-to-text is configured once per deployment rather than per company; one recording is capped
so it fits a single speech-to-text request; a failed transcription keeps the audio for download.

## Tried and ruled out

A separate in-person plan after the remote-call plan ships. The split between getting audio and
making a transcript decides the session table's shape and the provider interface, and both would
have to be redesigned afterwards.

Reusing the bot provider interface for in-person audio. It joins a call and returns a finished
transcript; an in-person meeting has no call and needs only speech-to-text.

## Watch out

The plan names parts that do not exist in the code. Check each named dependency against the code
before building on it.
- The storage trait is `FileStorage`, not `ObjectStore`, and it has no delete method. The plan's
  deletion rule needs one (now listed in its Step 04B).
- The audit log it reuses (`AuditLogPort`, `organization_audit_events`) belongs to the enterprise
  identity plan, which is not implemented.
- It skips sandbox companies "per Plan 01", and sandbox companies are not implemented either.
- There is no audio or speech-to-text code anywhere in the repo.

In the code:
- plan/08-meeting-bots/README.md (source split, rules 1 and 6)
- plan/08-meeting-bots/01-meeting-bot-contracts-consent-and-provider-port.md (Batch 01C)
- plan/08-meeting-bots/02-calendar-auto-join-and-manual-dispatch.md (Batch 02C)
- plan/08-meeting-bots/03-transcript-ingestion-and-workflow-handoff.md (Batch 03C)
- src/adapters/storage/mod.rs:42 (`FileStorage`)
- proposed keys: MEETING_STT_BASE_URL, MEETING_STT_API_KEY, MEETING_STT_MODEL
