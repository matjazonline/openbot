# 05 — Integration, Verification, and Operations

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Prove end-to-end reliability, privacy, consent enforcement, and deletion guarantees for Meeting
Bots across Zoom, Google Meet, and Microsoft Teams, document self-hosted and managed provider
setup, and pass the repository's full CI gate.

Depends on Steps [01](01-meeting-bot-contracts-consent-and-provider-port.md) through
[04](04-ui-governance-and-deletion-lifecycle.md).

## Batch 05A — End-to-end and adversarial verification suite

Add integration suites under `src/adapters/persistence/meetings/`:

1. **Full business meeting-to-approval journey:**
   - Calendar sync discovers a Zoom meeting opted into auto-join -> `MeetingDispatchWorker`
     dispatches bot -> provider webhooks advance `WaitingRoom` -> `InCall` -> `Transcribing` ->
     `Completed` -> transcript stored in `ObjectStore` & upstream media purged -> ingested into
     Sales Desk thread -> `meeting.completed` workflow extracts action items and parks a
     customer follow-up email on `decision.human` -> human approves -> outbound email delivered.
2. **Adversarial consent, SSRF, and cross-tenant ACL suite:**
   - Dispatch without `consent_confirmed` or with non-allowlisted URL (`https://evil.example/j/123`,
     `http://169.254.169.254/`) is rejected before provider dispatch.
   - Company B cannot query, download, share, or delete Company A's meeting sessions or webhook
     endpoints.
   - Low-access-level member or non-requester on a `private_requester` meeting receives `404`
     before `ObjectStore` access.
3. **Competing-claimants & deletion-cascade suite:**
   - Duplicate `Completed` provider webhooks admit at most 1 transcript ingestion and 1 workflow
     run.
   - Concurrent calendar sync + dispatch workers stay strictly within `max_concurrent_meetings`.
   - Deleting a completed meeting purges `ObjectStore` blobs, redacts thread attachment views, and
     emits `meeting.deleted`.

## Batch 05B — Operator docs, sample verification, and final full-suite gate

- Document managed (`ManagedMeetingApiDriver`) and self-hosted (`SelfHostedCaptureDriver`) setup,
  recording-consent compliance notice, retention tuning, and env vars in `docs/deploy.md` (naming
  only keys read by `src/infra/config.rs`).
- Verify `samples/meeting-followup-review.json` compiles in the shipped-workflow sample check.
- Refresh Trail index (`trail build`) if needed and run `trail check`.
- Run the **final full verification suite** before declaring completion:
  ```sh
  cargo fmt --check
  git diff --check
  python3 scripts/check-integration-docs.py
  ./scripts/check.sh
  ```
  Record exact commands, results, and any unavailable environment prerequisites explicitly.
