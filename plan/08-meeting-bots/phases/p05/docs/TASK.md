# MB-P05 • integrated journeys, setup and shutdown, metrics, samples, operator documentation and final targeted verification

Implement plan/08-meeting-bots with architecture and implementation best practices, only run targeted tests. Workflow implement-astra-reviewed-2-3. Follow ../../../README.md D1–D5, phase 05 original cards and the phase 05 focused matrix. One sequential phase batch. No full suite.

- Records at /home/mh/dev/openbot/plan/08-meeting-bots/phases/p05/docs. Root /root gpt-6.3-astra high per session metadata, /root/author gpt-6.2-sol xhigh and /root/reviewer gpt-6.3-astra high explicitly selected, worker runtime metadata and host compaction threshold unavailable.
- Worktree /home/mh/dev/openbot main, phase start, review base and HEAD e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418. Preserve all earlier uncommitted work, identified in logs/start.txt. Accepted predecessor MB-P04-B1-R3 at 95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f, see plan/08-meeting-bots/phases/p04/docs/HANDOFF.md. Exact exclusions for every snapshot are plan/08-meeting-bots/COORDINATION.md plan/08-meeting-bots/phases/p01/docs plan/08-meeting-bots/phases/p02/docs plan/08-meeting-bots/phases/p03/docs plan/08-meeting-bots/phases/p04/docs plan/08-meeting-bots/phases/p05/docs.
- Authority /home/mh/dev/openbot/plan/08-meeting-bots/COORDINATION.md revision 7. MB-I01 r1, MB-C001 r1, MB-C002 r1 and MB-C003 r1 acknowledged. Apply the p02 capture writer safeguards before any consumer or cleanup work. Pinned at logs/coordination-r7.md.
- Owned scope covers integrated journeys, setup and shutdown, metrics, samples, operator documentation and final targeted verification. Cargo serialized on shared checkout. Disposable local PostgreSQL prefix mb08_p05_ and ephemeral loopback ports. No commits, deployment, external messages or production resets.
- Implementation, review, verification and acceptance pending. Next action is the author's contract inventory, decisions and verification mapping. Final phase gate includes affected named families, path gates, fresh migration and SQLx preparation on schema or query changes, offline compilation, formatting and whitespace.

## Author decisions, contract impact and verification
### MB-P05-B1-D1 r1 • Aggregate operations metrics

2026-12-27. Coordination r7, MB-I01 r1 and MB-C001–C003 r1 apply. The
accepted predecessor is MB-P04-B1-R3 at
`95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f`.
This gate covers the production monitoring and shutdown boundary for card 05B.

Use the existing deployment monitoring service and trace sink for a small
read-only meeting-work snapshot. Give the sampler the same production
persistence and monitoring handles as the application. The serve supervisor
owns its cancellation token and join handle alongside the other meeting
workers. Sample at a fixed cadence with skipped missed ticks and a bounded
database wait and query. Shutdown can drop a sample in progress and joins the
loop. A failed sample records a bounded failure fact and keeps the previous
gauge values. It cannot change admission or progress cleanup. The sampling
loop has no detached work, saved observations, new endpoints or credential
requirements.

PostgreSQL projects aggregate counts for the finite unsettled job states
pending, leased, failed and outcome unknown. Emit all states on each successful
sample including zero, plus the total unsettled depth and accumulated retry
attempts in that inventory. Calculate the oldest outstanding cleanup age with
database time from the creation times of unsettled departure, provider purge,
storage purge, writer fencing, export retirement and erasure jobs and the
request times of unfinished durable erasure receipts. The aggregate intentionally
covers deployment-wide work. It emits only fixed metric and state labels and
numeric values. Company, user, meeting, URL, storage, audio and transcript
identifiers stay out of the projection and traces. This is snapshot telemetry
with no effect ownership, schema change or retained user data.

Exercise the actual production aggregate against seeded native work and
independent tenant activity. Show zeroes on an empty schema, separate counts
for pending, leased, failed and uncertain jobs, retries, and oldest outstanding
cleanup across job and receipt creation order. Settle the older obligation and
verify the age follows the next obligation. Use the existing monitoring adapter
test sink to prove the exact fixed names, dimensions and values. Hold a sample
and cancel under the production supervisor, then verify the sampler has stopped
and existing claim and cleanup recovery remains independent. Cross-check the
documented metric names and actual selection boundaries. Check dynamic SQL on
a fresh init schema, locked and offline compilation, path gates and only
matched targeted families.

The integration scenarios use the existing authorization, workflow, provider,
resumable writer, manifest, and erasure owners. Production setup and lifecycle
tests may extract the established composition seam to exercise actual readiness
and supervised loops with disposable fixtures. These tests and routine wiring
do not expand provider capabilities or change capture contracts. The verified
Google Calendar primary ID metadata scope and exact Outlook path remain part
of production setup and the integrated calendar proof.

#### Integration inventory and targeted verification

The current source matches the accepted P04 snapshot and the recorded P04
handoff. Preserve the reusable phase-local evidence and replay the following
families on the integrated revision using the fresh disposable host database.
Use a matched-test inventory to distinguish the intended families from empty
or omitted selections. MB-I01 r1 applies to the final gate.

| Card | Entry point, shared contract and decisive check |
| --- | --- |
| 01A | `meeting_domain_and_schema_` exercises the init constraints, exact company and session, encrypted credentials and scoped deletion replay. |
| 01B | `meeting_provider_webhook_` exercises both actual HTTP drivers, signature verification, callback inbox and competing claimants. The integrated fixture checks platform mappings, duplicate and reordered callbacks and one retrieval. |
| 01C | `meeting_stt_driver_` exercises the startup parser, both supported STT wire profiles, caps, deadline and redaction. Operator instructions reflect the actual transport and retention limits. |
| 02A | `meeting_manual_dispatch_` exercises chat confirmation, explicit HTTP consent and approved destinations, last-slot admission and lost acknowledgements. Preserve in-flight leave and quota release. |
| 02B | `meeting_calendar_sync_` exercises both vault-approved calendars, page and moved occurrence identity, grant loss, exact primary metadata request, and competing dispatch. Final calendar journey enters the literal sample from a real calendar-originated session. |
| 02C | `meeting_in_person_capture_` exercises private resumable upload, verification and lease boundaries, early body rejection, opaque keys, mixed quotas and cancellation. The recording cases retain no provider traffic. |
| 03A | `meeting_transcript_store_` exercises deterministic artifact manifests, interrupted writes, bounded normalization and purge after verified commit. |
| 03B | `meeting_workflow_handoff_` and the registered sample gates exercise literal source compile, quiet Desk and Room publication, trigger authority and review. Exact recipient, action and note scopes survive revocation and restart checks. |
| 03C | `meeting_in_person_transcription_` exercises sealed input, lost or expired lease, verified bytes and both retention policies. Reuse the production STT, storage cleanup and publication entry points in 05A. |
| 04A | `ui_meetings_authorization_` with new native fixture export and mounted Chromium replay verifies scoped list, SSE, visibility, download digest, valid foreign IDs and post-read denial. Also rerun the exact calendar authority and share substitution rechecks from P04. |
| 04B | `meeting_deletion_cascade_` exercises exact provider and object cleanup, held work, redrive, sibling isolation and transitive retirement. Replay the existing native host-to-real-memory fixture for exact acknowledgement. |
| 05A | `meeting_journey_` completes calendar and recording capture through native publication, the literal tool-free sample, and the scripted mail sink. Include approval, rejection, expiry and reviewer authority, scripted managed and self-hosted boundaries and cleanup and restart proofs. Reuse the exact previously accepted race fixtures when their production entry points already prove a listed case. |
| 05B | `meeting_setup_` exercises production composition, activation with valid and invalid capabilities, real supervised stop and retry recovery, and redacted metrics. Run the literal sample and listed guard and workflow regressions, path gates, fresh schema preparation and locked offline checks. Document exact known driver profiles, environment keys and operator procedures. |

MB-C001 r1 applies to host object capabilities and erasure. The journey must
show sealed private objects, recoverable writers and no erasure acknowledgement
until their keys are absent. MB-C002 r1 applies to the actual tool-free sample
and preserved acceptance evidence under retirement. MB-C003 r1 applies to the
current Google event and primary-calendar metadata permissions, Outlook's
exact metadata path and normalization before suppression. No live provider
claims will be drawn from the scripted peers.

MB-P05-B1-D1 r1 pinned for AR1 review. Awaiting independent design gate. Coordination r7 and starting digest unchanged.

MB-P05-B1-AR1 requires changes for F01 and F02 at design level. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r7 unchanged.
### MB-P05-B1-D1 r2 • Observable retry decisions and sampler proof

2026-12-27. Coordination r7, MB-I01 r1 and MB-C001–C003 r1 apply. This
addendum replaces the retry projection and completes failure and shutdown
verification in [D1 r1](MB-P05-B1-D1-r1.md). Source remains at the accepted
P04 snapshot, `95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f`.

**F01.** Expose the number of provider lifecycle jobs currently pending a
committed retry decision. The existing provider completion owner marks
`Completion::retry` with a fixed internal reason in the job's existing
`failure_code` column, under the same lease and settlement lock. The
subsequent committed healthy poll, settlement or redrive clears that marker
through its existing transition. The deployment gauge counts pending jobs
with that exact marker in the provider poll, departure and purge actions.
It measures marked retries awaiting their next claim. It is neither a
cumulative count nor a count of retries in all meeting queues. The separate
job-state gauges include unresolved and failed jobs. Claims, including
legitimate repeated tracking polls, add no retry label on their own.

Count independently exhausted storage and memory obligations in a separate
attention gauge with fixed storage and memory dimensions. Use unfinished
erasure receipts and the same purge state, retry cap and due predicate that
renders their attention state. An unresolved writer is still outstanding
storage custody. The independent metrics remain visible even if the
coordinator is pending with its attempt counter reset. The SQL result exposes
aggregate numbers only and changes no retry budgets or effect owners.

Drive two healthy polls through the real lifecycle worker and verify
increasing claims with zero marked retries. Inject a retryable provider
result through the same worker, observe one pending retry, and settle it
with a healthy result. Exercise a failed storage or memory obligation under
the production erasure owner until its independent budget is exhausted and
due. Observe its attention dimension while the coordinator has zero attempts.
Redrive that exact obligation, complete its cleanup and prove the attention
dimension clears. Keep an independent healthy job and an unrelated obligation
as controls. Document the metric boundaries exactly.

**F02.** Use a fixed server-side statement timeout local to the read-only
snapshot transaction, within the sampler's outer database wait deadline.
Test the production snapshot and monitoring loop with a successful nonzero
sample, then hold the real database query behind an independent table lock
until its deadline. Record only the fixed failure signal and preserve the
earlier gauges. Release the lock, change the outstanding work and prove the
next real sample refreshes the values. Exercise idle cancellation between
ticks and active cancellation with the query held. Join both through the
supervised ownership path and check that no new sample is emitted after exit.
The server timeout bounds a query that remains on its connection after the
client stops awaiting it. No snapshot failures mutate capture or erasure work.

MB-P05-B1-D1 r2 pinned for AR2 review of F01 and F02. Coordination r7 and starting digest unchanged.

MB-P05-B1-AR2 passed D1 r2 and closed F01–F02 at design level. Next action is implementation and verification of 05A–B and integrated journeys. Coordination r7 and starting digest unchanged.

### MB-P05-B1-R1 • Integrated production paths and targeted verification

2026-12-27. Coordination r7, MB-I01 r1 and MB-C001–C003 r1 applied. P04 R3
source `95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f`
was the starting handoff. D1 r1 and r2 governed the setup and telemetry
changes. P05 uses the accepted init schema. The preceding four phases'
providers, private object storage and capture boundaries, workflow
custody, cleanup owners, and authorization remain covered by their selected
integrated families.

The production setup now supervises the complete set of meeting workers and
the operations sampler with the same cancellation owner. Provider retry gauges
reflect the committed pending lifecycle retry marker. The read-only aggregate
reports unresolved job state, queue depth, oldest outstanding cleanup, and due
independent storage or memory attention. It has a two-second database statement
limit and a three-second sampling deadline. The deployed monitoring service
receives only fixed dimensions. Tests distinguish healthy repeated claims from
committed retries, hold the real aggregate behind an independent database lock,
check preservation and refresh of gauges, and join both idle and active probes.
The setup cases use the shared typed configuration and native HTTP composition
for default-off, remote-only, recording-only and full configuration, with
invalid webhook secret and missing private backend controls. Shutdown preserves
an armed dispatch whose same request identifier the restarted native poller
reconciles by lookup.

The scheduled journey exercises native Vault authorization, calendar browse and
save, the scan and prejoin claimants, signed duplicate and late callbacks,
verified source artifacts, upstream media purge, and the shipped JSON workflow.
Google Zoom executes the opted-in CRM branch. Outlook Teams verifies the exact
metadata permissions and takes the no-CRM branch. Both deliver the exact approved
email once through the scripted transport. The companion test exercises Desk
microphone and private remote capture with approval, rejection, review expiry
and reviewer removal, and requires zero delivery on every denied outcome. The
manual journey confirms a typed proposal, replays the native confirmation while
a dispatch request is held, and leaves against the original provider lookup
without publication. Invalid consent and URL cases make no provider request.
Both driver profiles exercise Zoom, Meet and Teams against loopback wire peers.

[Operator setup and recovery](../../../../../docs/deploy.md#meeting-capture-and-transcription) records
actual activation, supported provider capabilities, credentials and rotation,
consent, bounded capture and retention, uncertain dispatch, exact purge redrive,
recording recovery and deployment metrics. All managed and self-hosted
provider checks used loopback peers for the tested wire behavior.
Platform lobby timing, bot visibility and physical departure remain deployment
verification items. Browser media devices and provider, CRM, model, STT and email
peers are controlled fixtures. The memory receipt test uses the real local
standalone service HTTP route and a separate PostgreSQL 18.7 instance.

| Contract | Integrated replay and deciding observation |
| --- | --- |
| MB-C001 r1 | Verified private artifact pair before purge, interrupted writers in the capture and erasure families, physical removal after exact storage redrive, and production readiness refusing a missing private backend. |
| MB-C002 r1 | The shipped workflow runs with tool-free drafting for both capture sources. The literal sample and phase-three custody cases cover the approval fence, erasure and preserved accepted-effect evidence. The real memory-service receipt replay keeps retries bound to the provisioner in the original obligation. |
| MB-C003 r1 | Native calendar selections and automatic scans use the current Google event and primary-calendar metadata permissions, the Outlook default-calendar metadata route, and canonical identity before suppression. The targeted calendar family replays canonical scope, recurring occurrences and revoked owner authorization. |

The approved final runner substitution selected the thirteen family prefixes and
thirteen regression filters listed in
[host filters](logs/author-r1-host-filters.txt). The Gmail regression uses the
maintained exact entry point
`vault_authoring_gmail_mcp_examples_use_reviewed_tools_and_stop_without_scripts`.
The planned earlier name had no current match. The [matched inventory](logs/author-r1-host-inventory.txt)
records all names, including the case explicitly run through the local memory
HTTP fixture. The [per-card counts](logs/author-r1-card-counts.txt) map the
independent assertions to each original matrix row. The full runner remains
unexercised under MB-I01 r1 and the user's targeted-tests-only instruction.

| 05A row | Production proof and independent assertion |
| --- | --- |
| Manual remote | `meeting_journey_manual_confirmation_replays_then_leaves_inflight_create` drives the command parser and native HTTP confirmation against a held create. A paste produces no create, replay preserves the one operation ID, late acknowledgement uses the original lookup, and confirmed leave releases the slot with no publication. |
| Scheduled remote | `meeting_journey_scheduled_calendar_to_exact_reviewer_approved_email` runs both Vault flows through scans, claim, signed duplicate and late callbacks, one verified export pair, provider purge and exact mail. `meeting_calendar_sync_rule_edit_revocation_policy_and_competing_dispatch_for_both_providers` and `meeting_deletion_cascade_suppresses_a_held_moved_occurrence_after_rule_revision` cover occurrence changes, last-slot contention and held stale work. |
| Private to shared | `ui_meetings_authorization_private_export_revoked_after_storage` denies the non-requester company owner before any read and exercises loss of authority after storage. `meeting_workflow_handoff_room_is_quiet_and_roster_removal_revokes_header` submits the native same-Room share twice, rejects a valid different target, and checks one job, audit and quiet Room message with no addressed turn or delivery. It checks zero publication before sharing and revocation before further storage reads. |
| Record and upload | `meeting_journey_captures_to_approval_and_rejected_revoked_or_expired_review` starts a Desk microphone recording and runs actual workflow admission and mail. The capture and transcription families cover file inspection and independent destinations, held and replayed writer acknowledgements, duplicate finish, competing and expired lease claims, verified byte sequence and both audio-retention choices. |
| Reviewed follow-up | The Desk microphone and private remote journey both execute the shipped sample. Approval passes the exact draft to the email sink. Rejection, expired review and removed reviewer prevent delivery. The optional CRM branch and the no-CRM branch both run in the full scheduled journey. |
| Erasure | The selected `meeting_deletion_cascade_` and `meeting_in_person_transcription_` cases cover armed and unarmed dispatch, moved occurrence, live writer, held STT result, publication, completed private and shared capture, exact redrive, sibling preservation and native DELETE/reaper contention. The separately mounted memory service asserts acknowledgement across reply loss and replaced provisioner. `channel_call_integration_meeting_deletion_fences_the_late_result` retests the exact downstream late-result boundary. |

#### Execution results

The final offline test build used `cargo test --locked --offline --lib --no-run`.
The resulting test executable ran the three fully qualified cases in the
[exact filter list](logs/author-r1-host-exact-filters.txt) on a fresh PostgreSQL
18.6 fixture using `--exact --test-threads=2 --nocapture`. All three passed.
The complete focused replay on a second disposable fixture used the listed 26
filters and `--test-threads=2`. It selected 156 tests and returned 155 passes with one case run separately.
The one ignored test in that replay is the actual host-to-memory receipt case,
which passed explicitly in the isolated service HTTP fixture. The test runner
had `RUST_MIN_STACK=16777216` and an explicit fixture database. The selected
families are correlated to the original cards below.

| Card | Targeted family | Listed | Passed in host replay |
| --- | --- | ---: | ---: |
| 01A | `meeting_domain_and_schema_` | 9 | 9 |
| 01B | `meeting_provider_webhook_` | 16 | 16 |
| 01C | `meeting_stt_driver_` | 5 | 5 |
| 02A | `meeting_manual_dispatch_` | 11 | 11 |
| 02B | `meeting_calendar_sync_` | 7 | 7 |
| 02C | `meeting_in_person_capture_` | 13 | 13 |
| 03A | `meeting_transcript_store_` | 7 | 7 |
| 03B | `meeting_workflow_handoff_` | 15 | 15 |
| 03C | `meeting_in_person_transcription_` | 14 | 14 |
| 04A | `ui_meetings_authorization_` | 4 | 4 |
| 04B | `meeting_deletion_cascade_` | 15 | 14 |
| 05A | `meeting_journey_` | 5 | 5 |
| 05B | `meeting_setup_` | 6 | 6 |

The native PostgreSQL fixtures passed both browser exports. Chromium passed
all 20 mounted meeting cases and three workflow-sample editor cases. The owned
memory boundary passed one native host test and one standalone service fixture.
These checks cover the same production sources as the final replay. The final
fixture-only edits add same-Room confirmation and rejection feedback, and assert
the correct no-progress result of the scripted erasure failure.

Fresh host migration, exact dynamic SQL projection preparation and execution,
SQLx all-target metadata and locked offline all-target checks passed. The host
SQLx cache is unchanged. The source module executable passed eight tests while
scanning the current workspace. Formatting, whitespace, shell syntax, transport
and its script regressions, integration and integration docs, sample policy
and its script regressions passed. Trail was unavailable. Graft refreshed the
source graph with 51,470 nodes, 82,849 edges and 3,070 files.

The first selected runtime returned 153 passes, two fixture failures and the
separate memory fixture. The review fixture needed the feedback required by the
published rejection branch. The erasure fixture needed to expect zero progress
when the last eligible delete failed. Both exact corrected replays verified the
same production entry points. Two preceding SQLx checks exposed the transaction
executor Send bound and incomplete activation fixture wiring. A later offline
rebuild was interrupted before producing a binary. The complete prior failures,
corrected executions, exact commands and fixture identities are retained in the
[review manifest](logs/MB-P05-B1-R1.evidence.json).

Implementation source frozen at `4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496` for independent review.

MB-P05-B1-R1 frozen at 4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496. Initial HEAD and exclusions unchanged, coordination r7 matched. Evidence and assertion mapping in TASK and logs/MB-P05-B1-R1.evidence.json. 155 targeted tests and separately exercised real memory integration, eight module tests, 20 meeting and three workflow browser checks passed. Fresh SQLx preparation and offline compilation passed. Pending independent final integration and batch review.

MB-P05-B1-R1 requires changes for F03–F11. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r7 unchanged.

### MB-P05-B1-D1 r3 • Exact cleanup redrive for a retained meeting

2026-12-27. Coordination r7, MB-I01 r1 and MB-C001–C003 r1 apply. This
addendum addresses MB-P05-B1-F03 alongside [r1](MB-P05-B1-D1-r1.md) and
[r2](MB-P05-B1-D1-r2.md). It starts at the frozen R1 source,
`4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496`.
The operational requirement in README D3 and card 05B covers cleanup both
before and after a deletion fence.

Add `open_bots meetings redrive-cleanup <COMPANY_UUID> <MEETING_UUID> <JOB_UUID>`
under the existing deployment shell and database credential boundary. Require
all three typed identifiers. The existing receipt-scoped `meetings redrive`
continues to own recovery after a deletion fence. Document how the deployment
operator identifies a failed scoped job and how to select the command.

In one transaction, stabilize the company under the existing custody lock and
lock the exact session with the ordinary scoped `load_session` owner. Require
an extant session with no deletion fence. Update only the given failed job
with the same company, session and current generation. Limit eligible actions
to `leave_provider`, `purge_provider`, `purge_objects`, `fence_capture_uploads`
and `retire_exports`. Provider jobs belong to a remote source. Chunk purge and
capture-writer fence belong to in-person capture. Export retirement serves both
sources. The reset grants a fresh attempt budget and sets the original row due.
Only the existing provider lifecycle, recording cleanup and export retirement
workers can claim or settle that row. Their normal eligibility, leave-before-purge,
lease and effect checks continue to apply. A restored request does not create
an erasure receipt, change a generation, open admission, restart transcription
or publication, alter a retained manifest, or reclaim a settled obligation.
It preserves the original provider request/handle, object/writer inventory and
job identity. No external I/O runs in the operator command.

Use the existing session-before-job order so deletion and redrive serialize.
If redrive wins, the later deletion fence uses its existing local cancellation
and provider custody rules. If deletion wins, the retained path refuses and the
receipt-scoped path is authoritative. Wrong company, session, generation or job,
unsupported actions and non-failed rows return the existing hidden error. Competing
operators can reset an exact job once. A crash before commit leaves it unchanged;
regular polling can recover a committed reset without an in-process wakeup.
There is no new schema or authority surface for companies or ordinary users.

Proof uses the real remote purge and recording cleanup owners to fail the last
eligible retry on existing obligations, refuses the wrong scopes and actions,
then calls the exact operator reset and resumes with a fresh worker. Verify the
same remote request/handle or chunk key, durable settlement, readable identical
transcript, absence of new capture/publication/deletion and rejection of settled
replays. Exercise export retirement and writer fencing with the same exact reset
against their original unresolved inventory, and verify departure preserves its
ordering prerequisite. Lock-based controls cover competing operators and the
existing deletion handoff. Exercise the process CLI parse and dispatch path as
well as its bound store command. Run affected focused families, fresh PostgreSQL
SQLx metadata and exact dynamic SQL checks, and update the operations guide.

MB-P05-B1-D1 r3 is pinned for the independent F03 gate. Source remains frozen pending the gate.

AR3 reopened for D1 r3 on F03 and retained-meeting cleanup. Coordination r7 unchanged. digest: 4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496

MB-P05-B1-AR3 requires changes for F12 at design level. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r7 unchanged.

### MB-P05-B1-D1 r4 • Redrive follows current cleanup ownership

2026-12-27. Coordination r7, MB-I01 r1 and MB-C001–C003 r1 apply. This
amends the eligibility and custody transfer in [D1 r3](MB-P05-B1-D1-r3.md)
for F12. Source remains at R1
`4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496`.

The retained operator reset enforces current worker eligibility in addition to
D1 r3's scope and existing failed state. Share the effective recording cleanup
predicate across claim, liveness and reset. Detached-writer fencing is eligible
only while the in-person meeting is recording, transcribing, completed or
failed. Chunk purge is eligible on completed or cancelled recordings, or on a
failed recording with recorded retirement or a due current retention deadline.
Re-evaluate that policy at reset time under the session lock. Refuse a provider
purge while departure is unresolved by the same predicate the lifecycle owner
uses. Restore departure first. The ordinary export retirement, source,
generation and deletion-fence guards still apply. The selected owner can claim
a successful reset when it polls, subject to authorization and policy changes
after the reset. A reset reports scheduling, never completion.

Native recording cancellation transfers every unresolved chunk and writer to
existing purge ownership. In the cancellation transaction retire the superseded
`fence_capture_uploads` row whether it is pending, leased or failed. Clear its
failure marker and lease as it leaves the operational failure inventory. A
settled fence retains its terminal history. Leave the existing physical object
and writer records for purge. The purge owner confirms writer settlement before
object removal as before. Deletion continues to coordinate equivalent cleanup
through the existing durable erasure receipt and provider jobs.

Drive a real detached writer to a failed fence while the recording is live.
Hold each first operation on an independent connection, then run both orders.
Cancellation first transfers custody and makes a late exact reset refuse. A
reset first schedules the fence, then cancellation retires the scheduled row
and transfers custody. In both paths prove the original purge owner resumes
without a wakeup, observes writer settlement before key removal, removes only
that recording's custody, and leaves zero failed or pending fence duplicates.
Add controls for a failed chunk purge with a future retention deadline and for
purge blocked by outstanding outbound departure. Release them through current
policy and successful original departure, then verify the exact reset is
claimable and identities and settled work are preserved. Run the existing
recording cleanup, deletion and provider lifecycle regressions with the new
operator cases to retain both pre-fence and receipt-scoped guarantees.

MB-P05-B1-D1 r4 is pinned for the independent F12 recheck. Source remains frozen pending the gate.

AR4 requested for F12 and D1 r4. Coordination r7 unchanged. digest: 4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496

AR4 passed D1 r4 and closed F12 at design level. Resume F03–F11 corrections. Coordination r7 unchanged. digest: 4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496

### MB-P05-B1-R2 • Retained cleanup and integrated production replays

2026-12-27. Coordination r7, MB-I01 r1 and MB-C001–C003 r1 apply. The
correction starts at the frozen R1 snapshot
`4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496`.
The retained cleanup command and cancellation handoff follow [D1 r3](logs/MB-P05-B1-D1-r3.md)
and [D1 r4](logs/MB-P05-B1-D1-r4.md), accepted at AR4. The correction
uses the same init schema and existing claimants. The new operator command
requires deployment shell access and its database credential.

| Finding | Production case and discriminating assertion |
| --- | --- |
| F03 | `meeting_setup_retained_provider_redrive_keeps_departure_order_and_original_handle` drives the actual lifecycle owner through final-attempt provider outage, wrong scopes, competing callers, departure dependency and the original scoped provider effects after reset. `meeting_setup_retained_recording_purge_redrive_leaves_the_transcript` does the same for an actual temporary chunk, including a failed non-cleanup job refusal. `meeting_transcript_store_bounds_export_cleanup_open_failures_and_abandoned_claims` redrives the exact persisted export retirement job. Each proof preserves the committed transcript and tests a settled replay. The actual deployment binary also runs the scoped operator command against the real retained-purge fixture. |
| F04 | `meeting_setup_fresh_process_config_controls_worker_and_inspection` isolates the actual environment parser across default, recording-only, worker-only and full modes. It checks recording with no provider credentials, refusal of an unset self-hosted capability, enabled provider dispatch to the scripted worker, and file admission with both negative and positive inspection attestations. The fixture injects the local peers after production HTTPS/profile validation and before runtime composition. Existing native readiness cases keep the invalid webhook secret and missing private backend controls. |
| F05 | `meeting_setup_supervised_publication_joins_and_resumes_original_binding` uses the startup publisher installation and exact nine supervisor identities. It stops while canonical publication has committed and binding admission is held, joins every handle and resumes the same leased job by polling after expiry. Its only quiet message and run survive without duplicates. `meeting_setup_supervised_shutdown_preserves_armed_dispatch_for_restart` retains the separate original-dispatch recovery proof. |
| F06 | `meeting_manual_dispatch_mailbox_and_room_command_canary_avoids_canonical_posts` posts a bare supported URL through authenticated native chat and verifies the ordinary message with zero meeting intents, sessions, jobs, audit entries or provider requests. It sends the explicit command and confirmation on the same Desk, replays while the provider create is held and requests leave before release. Lookup and leave use the original provider request and handle, then release quota with no publication. |
| F07 | `meeting_journey_captures_to_approval_and_rejected_revoked_or_expired_review` sends duplicate finish on the actual Desk microphone capture. An independent database barrier proves a second worker cannot enter STT while the first owns it. The recording worker removes the verified chunk row and original private key after commit. Native downloads hash both retained transcript exports before the actual binding reaches one quiet message and one run. The same approved draft reaches the scripted mail sink once. |
| F08 | `meeting_journey_native_delete_contends_with_active_stt_in_both_orders` and `meeting_journey_native_delete_contends_with_active_publication_in_both_orders` send authorized DELETE against a held response or policy call, and against the real worker holding a commit barrier in the reverse order. They verify the winning state and immediate native denial, reject further protected release, and drain the receipt and exact keys with a new polling owner while the sibling remains intact. The publication cases retire the existing canonical message and distinguish whether workflow admission had already won. |
| F09 | `meeting_deletion_cascade_overdue_capture_reaper_races_the_native_delete_receipt` holds receipt creation behind an independent relation lock. It proves the manual-first `SKIP LOCKED` outcome and the reaper-first native caller waiting on the exact winning backend. After restart the native receipt replays with one deletion event and a surviving sibling. |
| F10 | `meeting_setup_operations_sink_reports_fixed_retry_and_attention_dimensions` exercises the production supervisor and monitoring sink. It checks the complete serialized gauge key set and values with one actual provider retry, one exhausted storage key and two independently exhausted memory operations. The exact redrives and subsequent worker settlement clear all three signals. The memory acknowledgement fixture for this telemetry test is a controlled port, separate from the real service HTTP replay. |
| F11 | `meeting_in_person_transcription_pin_competing_claims_and_retained_cleanup` disables retention after a completed retained export and verifies the original bytes and committed manifest persist. Native deletion revokes access and physically removes the objects. The guide now states the consent confirmation limitation and describes the actual retention boundary and authorized removal. |
| F12 | `meeting_setup_detached_writer_redrive_and_native_cancellation_preserve_purge_ownership` creates an actual detached writer through lost acknowledgement and upload repair, then exhausts the fence against a controlled storage outage. It drives active recovery and both ordered native cancellation/redrive races. Cancellation removes the duplicate fence from the failed or pending inventory. A held original writer keeps its key until the existing purge owner confirms settlement. `meeting_in_person_transcription_retry_exhaustion_and_current_retention_deadline` exercises failed-recording purge refused before the retention deadline and resumed once current policy makes it eligible. The retained-provider test refuses a blocked purge while its exact departure is outstanding. |

MB-C001 r1 applies to the actual verified chunk replay, original export and writer
settlement before key removal. MB-C002 r1 applies to native authorization and
derivative fencing, the literal tool-free sample and the erased publication
controls. MB-C003 r1 continues to apply to the current scoped calendar journeys,
which are included in the consolidated focused replay.

#### Execution results

The final locked offline test executable passed all fourteen exact correction
cases on fresh PostgreSQL 18.6. A second fresh fixture selected 164 tests from
13 families and 13 named or family regression filters. It passed 163 cases,
with the actual memory service case exercised separately. The
[exact test names](logs/author-r2-host-exact-filters.txt), [integrated filter list](logs/author-r2-host-filters.txt)
and [matched inventory](logs/author-r2-host-inventory.txt) record the exact
selection. The normal host matrix reported the separately mounted memory case
as ignored. That exact host case and the real service fixture both passed.

| Card | Targeted family | Listed | Passed in host replay |
| --- | --- | ---: | ---: |
| 01A | `meeting_domain_and_schema_` | 9 | 9 |
| 01B | `meeting_provider_webhook_` | 16 | 16 |
| 01C | `meeting_stt_driver_` | 5 | 5 |
| 02A | `meeting_manual_dispatch_` | 11 | 11 |
| 02B | `meeting_calendar_sync_` | 7 | 7 |
| 02C | `meeting_in_person_capture_` | 13 | 13 |
| 03A | `meeting_transcript_store_` | 7 | 7 |
| 03B | `meeting_workflow_handoff_` | 15 | 15 |
| 03C | `meeting_in_person_transcription_` | 14 | 14 |
| 04A | `ui_meetings_authorization_` | 4 | 4 |
| 04B | `meeting_deletion_cascade_` | 15 | 14 |
| 05A | `meeting_journey_` | 7 | 7 |
| 05B | `meeting_setup_` | 12 | 12 |

The published deployment binary built with `cargo build --locked --offline --bin open_bots`.
The [deployment subprocess replay](logs/author-r2-host-cli-exact.txt) verified
wrong-company refusal, exact retained provider redrive and final settlement
against a separate fresh database. Fresh schema migration, five changed SQL
statements prepared, a scoped empty reset, SQLx all-target metadata and locked
offline all-target compilation passed. The host SQLx cache is unchanged.
The gates covered formatting, whitespace, source discovery, transport,
integration, integration docs and the workflow sample boundary. Two native
browser fixtures and all twenty Chromium cases passed. The unchanged
[workflow editor browser coverage](logs/author-r1-samples-browser.txt) passed
three cases in R1. The source graph was refreshed with Graft because the Trail
CLI remains unavailable.

The first correction run passed twelve exact cases. Its two failed fixture
assertions expected a single row during an armed create and no remaining poll
after acknowledged departure. The corrected replays check exact dispatch and
poll lease identity, preserve the original operation and prove the locally
retired poll makes zero provider calls. An opt-in CLI diagnostic exposed a
synchronous child wait preventing the test runtime's database rollback. The
final fixture uses a timed, awaited subprocess against the same production
executable. The [evidence manifest](logs/MB-P05-B1-R2.evidence.json) retains
those outcomes and the superseding results. Verification used only selected
checks under MB-I01 r1. The tested provider behavior is local wire conformance,
with live admission, visibility and physical departure left to deployment checks.

Implementation source frozen at `fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6` for independent recheck.

MB-P05-B1-R2 frozen at fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6. Initial HEAD and exclusions unchanged, coordination r7 matched. Evidence and assertion mapping in TASK and logs/MB-P05-B1-R2.evidence.json. 163 targeted tests across all cards, separately mounted real memory integration, 14 correction cases, deployed CLI invocation on isolated test fixtures, 20 Chromium meeting cases and prior 3 sample browser checks. Fresh SQLx preparation and offline compilation passed. Pending independent correction and integration review for F03–F12.

MB-P05-B1-R2 requires changes for F03 deletion and competing operator verification. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r7 unchanged.

### MB-P05-B1-R3 • Retained cleanup crosses the native deletion fence

2026-12-27. Coordination r7, MB-I01 r1 and MB-C001–C003 r1 apply. This
recheck starts from R2
`fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6`.
The remaining F03 proof uses the existing recovery and deletion owners under
D1 r3 and r4. The changes are confined to tests and their shared lock fixture.

| F03 requirement | Decisive observation through the production path |
| --- | --- |
| Two operators contend on one failed obligation | Hold the meeting job table from an independent connection. Observe the first reset blocked after taking the session lock, then observe the second reset waiting on that exact backend. Releasing the table lets the first reset succeed and the second refuse. The genuine provider workers then recover the existing departure and purge. |
| Retained reset commits before native DELETE | The same barrier chain forces the operator first. The authorized native DELETE advances the generation and keeps the original provider request, handle and already scheduled purge row. A late retained reset refuses and the receipt-scoped command refuses the pending job. |
| Native DELETE commits before retained reset | The barrier holds authorized DELETE first. The losing retained reset refuses. The original failed provider job remains visible to the receipt-scoped command. A wrong receipt and the receipt's pending coordinator each refuse. The matching receipt resets the failed purge once. |
| Custody and settlement after either order | Native reads deny access immediately. Fresh lifecycle polling settles the original handle exactly once, with one original failed purge and one successful provider call. The same receipt replays after erasure, the audit records one deletion, and the sibling's verified object survives. |

Reuse R2 verification for unchanged production behavior, provider activation,
calendar, workflow, browser and memory coverage. Run the exact retained-provider
and native-DELETE overlap cases, the existing receipt-scoped provider recovery
case, the normal locked offline test build, and fresh SQLx metadata preparation
for the new fixture queries. Keep verification targeted under MB-I01 r1.

The locked offline host test build and all three [exact replays](logs/author-r3-host-exact.txt)
passed. The production subprocess redrive proof passed again. The R2 test
inventory retained all 164 names and added the new native deletion case.
Fresh PostgreSQL migration, the dynamic fixture SQL in server preparation,
SQLx all-target metadata preparation, formatting, whitespace and Graft graph
refresh passed. The host SQLx cache is unchanged. An earlier compile reported an
internal helper import error. The fixture now uses the helper result fields,
and the corrected build and replay pass. Unchanged R2 production checks, browser,
workflow, memory and boundary evidence are linked in the
[validated R3 evidence](logs/MB-P05-B1-R3.evidence.json). Live provider behavior
and the full runner retain the R2 limitations under MB-I01 r1.

Implementation source frozen at `a6b7366c96edcf70d2cea1ec0a5bdd2fdf2bef66b1b5b1114f4a506c5a82f380` for independent recheck.

MB-P05-B1-R3 frozen at a6b7366c96edcf70d2cea1ec0a5bdd2fdf2bef66b1b5b1114f4a506c5a82f380. Initial HEAD and exclusions unchanged, coordination r7 matched. Evidence and assertion mapping in TASK and logs/MB-P05-B1-R3.evidence.json. Three final affected tests passed including the deterministic deletion and operator races. SQLx cache unchanged, no changes outside tests since R2. Pending final independent F03 and integration recheck.

## Accepted and integrated on 2026-12-27

All thirteen cards are accepted in the sequential worktree on main, without commit or deployment. The unchanged start, review base and HEAD are e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418. Root verified final digest a6b7366c96edcf70d2cea1ec0a5bdd2fdf2bef66b1b5b1114f4a506c5a82f380 with the original exclusions after independent [MB-P05-B1-R3 PASS](REVIEW.md) and again after cleanup. No unresolved findings. Coordination r7 matched at review and acceptance. Revision 8 records only the final dispositions, with MB-I01 and MB-C001–003 r1 satisfied. Both pinned copies are in logs. No pending cross-phase requests.

| Phase | Independent notes | Final implementation pass |
| --- | --- | --- |
| 01 | [MB-P01-B1-AR1–AR2 and R1–R2](../../p01/docs/REVIEW.md) | MB-P01-B1-R2 |
| 02 | [MB-P02-B1-AR1–AR3 and R1–R3](../../p02/docs/REVIEW.md) | MB-P02-B1-R3 |
| 03 | [MB-P03-B1-AR1–AR5 and R1–R3](../../p03/docs/REVIEW.md) | MB-P03-B1-R3 |
| 04 | [MB-P04-B1-AR1–AR3 and R1–R3](../../p04/docs/REVIEW.md) | MB-P04-B1-R3 |
| 05 | [MB-P05-B1-AR1–AR4 and R1–R3](REVIEW.md) | MB-P05-B1-R3 and final combined integration |

All 14 implementation manifests passed retention validation in logs/MB-P05-final-evidence-validation.txt. Earlier failures and corrections remain in their original records. R2 exercised 163 selected host tests plus the real memory-service case separately. R3 changed two test files only and exercised the three affected cases, independently replayed by B. The resulting 165-test inventory was not rerun in one invocation. Verification includes 20 Meetings and three workflow browser checks, fresh migrations, SQLx preparation, offline compilation and the affected path gates. The user restricted verification to targeted checks. No full runner or live provider and cloud conformance run. Live-only meeting execution, external media worker requirements and reset-only migration apply. See [operator setup](../../../../../docs/deploy.md#meeting-capture-and-transcription). Both isolated databases and task-specific fixtures have been removed. No outstanding worker activity or remaining implementation action.
