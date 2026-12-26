# 05 — Integration, Verification, and Operations

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Prove end-to-end reliability, privacy, consent enforcement, and deletion guarantees for Meeting
Bots across Zoom, Google Meet, and Microsoft Teams and for in-person recordings, document
self-hosted and managed provider setup and the STT endpoint, and pass the repository's full CI
gate.

Depends on Steps [01](01-meeting-bot-contracts-consent-and-provider-port.md) through
[04](04-ui-governance-and-deletion-lifecycle.md).

## Batch 05A — End-to-end and adversarial verification suite

Add integration suites under `src/adapters/persistence/meetings/`:

1. **Full business meeting-to-approval journey:**
   - Calendar sync discovers a Zoom meeting opted into auto-join -> `MeetingDispatchWorker`
     dispatches bot -> provider webhooks advance `WaitingRoom` -> `InCall` -> `Transcribing` ->
     verified artifacts stored in private `FileStorage` -> `Completed` -> upstream purge and ingestion into
     Sales Desk thread -> `meeting.completed` workflow extracts action items and parks a
     customer follow-up email on `decision.human` -> human approves -> outbound email delivered.
2. **Adversarial consent, SSRF, and cross-tenant ACL suite:**
   - Dispatch without `consent_confirmed` or with non-allowlisted URL (`https://evil.example/j/123`,
     `http://169.254.169.254/`) is rejected before provider dispatch.
   - Company B cannot query, download, share, or delete Company A's meeting sessions. Its
     callback credentials cannot advance Company A's sessions.
   - Low-access-level member or non-requester on a `private_requester` meeting receives `404`
     before `FileStorage` access.
3. **Competing-claimants & deletion-cascade suite:**
   - Duplicate provider readiness callbacks produce one transcript, one publication and at most
     one workflow run per eligible logical binding.
   - Concurrent calendar sync + dispatch workers stay strictly within `max_concurrent_meetings`.
   - Deleting a completed meeting purges `FileStorage` blobs, redacts thread attachment views, and
     emits `meeting.deleted`.
4. **In-person recording suite:**
   - Full journey: a user starts a recording for the Sales Desk -> chunks upload -> finish ->
     `MeetingTranscriptionWorker` calls the scripted STT endpoint -> transcript stored in
     `FileStorage` and chunks deleted -> ingested into the Sales Desk thread -> the same
     `meeting.completed` workflow parks a follow-up email on `decision.human`.
   - Adversarial: start without consent or with `in_person_enabled` off is rejected; Company B and
     a non-requester in Company A cannot upload a chunk to, finish, download or delete a private
     session owned by Company A's requester; an `in_person` session never reaches a `MeetingBotProvider` driver.
   - Competing claimants: duplicate finish requests and competing transcription workers produce
     one transcript, one ingestion and one workflow run; a deletion that races a chunk upload
     leaves no chunk behind.

### Workflow card 05A

**Entry** — Start the composed router and workers against isolated PostgreSQL. Build two
companies, an owner, a requester, a restricted reader, a revoked reader, one Desk, one Room
and one active binding. Use a private storage double with a key inventory, delayed writes and
read counters. Replace network peers with scripted servers. Retain the real signature verifier,
grant checks, SQL, manifest parser, authorization, workflow compiler and decision settlement.

| Journey | Drive through the production entry point | Evidence to collect |
| --- | --- | --- |
| Manual remote | Submit a pasted URL, follow with explicit chat confirmation, retry, then leave while dispatch is in flight | No effect on paste, one dispatch key, one eventual leave, quota released, no publication |
| Scheduled remote | Run Google and Outlook scans, move an instance, deliver signed callbacks twice and out of order | One live handle for the current occurrence, a single canonical artifact pair, upstream purge receipt |
| Private to shared | Finish privately, attempt owner access, share twice to one Room, try a different target | No pre-share read or run, one quiet message and one audit event, no cross-target copy |
| Record and upload | Exercise microphone and file separately, interrupt a chunk, resume, finish twice, expire a lease during STT | Ordered verified bytes, one committed manifest, no bot calls, correct audio retention |
| Reviewed follow-up | Run the shipped JSON for both sources with approval, rejection, expiry and reviewer revocation | Exact approved payload reaches a scripted mail sink once. Other branches deliver zero messages |
| Erasure | Delete during dispatch, upload, STT, publication and after completion. Race the reaper and restart cleanup | Access blocked immediately, pending effects fenced, ledger drained, one deletion event, sibling meeting intact |

Exercise Zoom, Meet and Teams across managed and self-hosted contracts. Run at least one full
calendar-to-approval and one recording-to-approval journey. For each race, use distinct database
connections and a barrier at claim or acknowledgement. Force both commit orders and a stale
execution after lease takeover. Assert effects by scoped IDs, including zero forbidden provider,
storage, mail and workflow calls. Restart between durable steps with wakeups suppressed to prove
polling recovers. Release barriers and drain test-owned work even on failure.

**Exit** — Preserve sanitized counts, receipts and failure observations for each journey.
Distinguish local contract evidence from any live provider runs. Record gaps by provider and
platform. A fake webhook alone cannot establish that a real bot is visible or leaves the call.

## Batch 05B — Operator docs, sample verification, and final full-suite gate

- Document managed (`ManagedMeetingApiDriver`) and self-hosted (`SelfHostedCaptureDriver`) setup,
  recording-consent compliance notice, retention tuning, and env vars in `docs/deploy.md` (naming
  only keys read by `src/infra/config.rs`).
- Document in-person recording in the same guide: the `MEETING_STT_*` keys, the per-session audio
  cap and what it means for meeting length, that audio is sent to the configured STT endpoint and
  that OpenBots cannot purge it there, that a phone lock can interrupt capture, and that
  speaker separation depends on the endpoint. The consent notice says OpenBots records the
  recorder's confirmation and does not verify it.
- Verify `samples/meeting-followup-review.json` compiles in the shipped-workflow sample check.
- Check setup against the actual startup parser, routing and worker composition. Document
  activation, supported provider capabilities, secret rotation, limits, failed-audio recovery,
  retention and deletion limits. Include the steps for reconciling an uncertain dispatch,
  retrying a failed purge and disabling new capture while cleanup drains.

### Workflow card 05B

**Entry** — Reconcile the preceding cards against the integrated tree. Verify the default-off,
remote-only, recording-only and fully configured paths through production setup. Exercise
invalid secrets and missing private storage. Match operator-visible errors to actual behavior.
Confirm all background workers stop on shutdown, with unfinished jobs recoverable on restart.

1. Re-run the literal sample and regression tests below. Check published instructions from a
   fresh configuration using scripted peers. Ensure metrics expose bounded status, retries,
   oldest pending cleanup and queue depth without names, URLs, audio or transcript labels.
2. Run the final gate below. For failures, record the first failing command and evidence,
   repair the cause and repeat affected checks. Repeat the full gate for cross-cutting changes.
3. Reconcile all thirteen card IDs, including deferred checks from earlier phases. Document
   remaining limitations and the actual tested driver profiles.

**Exit** — Report the integrated revision, exact commands, matched counts, database and browser
coverage, failed or unavailable checks and the full runner summary. Leave verification incomplete
where a prerequisite is missing.

## Focused verification matrix

Use the repository root. Read `scripts/check.sh`, `src/adapters/persistence/test_support.rs`
and the applicable subtree instructions. Use an isolated disposable PostgreSQL database per
concurrent implementation workspace. Test initialization can truncate tables. Keep
`ALLOW_MISSING_DATABASE_URL` unset. The example uses a fresh database on the local default
PostgreSQL server with a role allowed to create databases. Use the same host and role for
creation, migration and removal. Run in one shell and stop on error.

```sh
meeting_db="open_bots_meetings_$$"
createdb --host=localhost --port=5432 --username="$(whoami)" "$meeting_db"
export TEST_DATABASE_URL="postgres://$(whoami)@localhost:5432/$meeting_db"
unset ALLOW_MISSING_DATABASE_URL
DATABASE_URL="$TEST_DATABASE_URL" SQLX_OFFLINE=false cargo sqlx migrate run
SQLX_OFFLINE=true cargo check --locked --offline --all-targets
```

After each init migration edit use a new disposable database and repeat migration. Regenerate
SQLx metadata against it for changed query macros with
`DATABASE_URL="$TEST_DATABASE_URL" SQLX_OFFLINE=false cargo sqlx prepare -- --all-targets`.
Review the cache diff. Exercise dynamic queries against PostgreSQL as well.

For each card, run its row using the exact test family in place of `meeting_domain_and_schema_`
in the following example. The family names are planned. Check that the selected tests include
the required database races and that each filter matches at least one test.

```sh
cargo test --locked --offline --lib -- meeting_domain_and_schema_ --list
cargo test --locked --offline --lib -- meeting_domain_and_schema_
```

| Card | Test family | Required observation and additional checks |
| --- | --- | --- |
| 01A | `meeting_domain_and_schema_` | Direct invalid SQL fails, envelope context swaps fail, private deletion replays |
| 01B | `meeting_provider_webhook_` | Both driver contracts, signature before decode, two claimants and one retrieval intent. Transport gate |
| 01C | `meeting_stt_driver_` | Configuration matrix, wire-size limits, timeouts, redacted errors |
| 02A | `meeting_manual_dispatch_` | Chat and HTTP confirmation, last-slot race, lost dispatch acknowledgement. Transport gate |
| 02B | `meeting_calendar_sync_` | Both calendars, pages, occurrence identity, revocation and competing dispatch. Integration gates |
| 02C | `meeting_in_person_capture_` | Reject before body read, mixed quota race, chunk replay and sweep |
| 03A | `meeting_transcript_store_` | Deterministic exports, interrupted writes, bounded normalization and purge after commit |
| 03B | `meeting_workflow_handoff_` | Quiet Desk and Room, publication replay, binding races and actual sample. Transport and sample gates |
| 03C | `meeting_in_person_transcription_` | Hash failure, stale lease, both retention modes and cleanup retry |
| 04A | `ui_meetings_authorization_` | Browser, SSE, visibility and post-read revocation. Run the new native-page fixture and browser test |
| 04B | `meeting_deletion_cascade_` | Late writes, reaper contention, actual memory tombstone acknowledgement and purge redrive |
| 05A | `meeting_journey_` | Composed journeys and restart proofs in the table above |
| 05B | `meeting_setup_` | Production activation matrix and shutdown, followed by final gate |

### Path gates and existing regressions

Run formatting and whitespace checks for each implementation batch. For added or moved Rust
files run the source module test. Apply the relevant path gates whenever those paths change.

```sh
cargo fmt --all -- --check
git diff HEAD --check
cargo test --locked --offline --test source_modules
```

For transport changes verify `bash -c 'type -P rg'` finds a binary, then run
`scripts/tests/transport-boundary.sh` and `scripts/transport-boundary-check.sh`. For integration changes run
both `python3 scripts/integration-boundary.py` and `python3 scripts/check-integration-docs.py`.
Register new conformance families in the existing inventory. For 02C and 04A run the existing
guard regressions. For 04A add the following fixture producer and browser test, registering
them in `scripts/check-support.sh` and `scripts/check.sh` with a dedicated fixture directory.

```sh
cargo test --locked --offline --lib -- knowledge_scope_upload_http_requires_first_unit_and_rejects_before_collecting_file_body knowledge_view_attachment_denial_precedes_storage_and_filename_access
export MEETINGS_BROWSER_FIXTURES="$(mktemp -d)"
cargo test --locked --offline --lib -- --ignored dump_meetings_browser_fixtures
node --test scripts/tests/meetings-browser.mjs
```

For 03B and 05B include the following existing regressions alongside the new literal JSON test.
If adding a registered workflow fixture, include it in `Fixture::ALL`. The matrix must exercise
the published artifact as well as any programmatically generated equivalent.

```sh
scripts/transport-boundary-check.sh
python3 scripts/workflow-sample-boundary.py
cargo test --locked --offline --lib -- test_context_only_quiet_mode_ingestion room_authorization_ingest_admits_the_roster_only workflow_trigger_kind_and_external_enums_round_trip trigger_admission_spine_unit_
cargo test --locked --offline --lib -- workflow_fixtures_ workflow_storage_restores_all_frozen_fixtures_and_child_identity vault_authoring_gmail_examples_compile_and_execute_only_scripted_effects
node --test scripts/tests/workflow-samples.mjs
```

### Final full-suite gate

After focused verification, drop only the disposable database created above with
`dropdb --host=localhost --port=5432 --username="$(whoami)" "$meeting_db"` and unset
`TEST_DATABASE_URL`. Supply a PostgreSQL maintenance
`DATABASE_URL` with database creation rights to the full runner. It creates its own database.
Check the runner prerequisites for browser tooling, service dependencies and network isolation.

```sh
git diff HEAD --check
trail build
trail check
./scripts/check.sh
```

Inspect the summary for formatting, offline all-target compilation, migrations, SQLx metadata,
database tests, native browser tests, stack and lease budgets, service checks and any
platform-specific gates left to CI. Preserve command status and sanitized evidence per card.
The plan-only documentation edit uses link, inventory and whitespace checks.
