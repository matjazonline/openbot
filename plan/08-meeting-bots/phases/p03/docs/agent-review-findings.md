# MB-P03 review findings

## MB-P03-B1-F01

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P03-B1-D1 r1](logs/MB-P03-B1-D1-r1.md) · /home/mh/dev/openbot main · 03371f90e0e1bed241fa489c3086c0e6f7f818ecc982fb3c253e8787cd52d4ab. [MB-P03-B1-AR1](agent-review-notes.md#mb-p03-b1-ar1).

**High · actionable schema and endpoint custody.** D1 r1 lines 23–24 and 36 promise a microphone pin on the first live transcription claim while preserving the seal. P02 recording.rs:224–249 seals before enqueue. The init migration at 25545–25558 and 25582–25597 accepts a null microphone pin but then freezes stt_destination_sha256 with sealed_at. Updating the existing slot at claim fails. The decision names no other owner or safe allowed transition. Identify the durable pin owner, scope and first-write fence, preserving existing file inspection and immutable seal facts. Prove through actual microphone finish and competing claims that exactly one destination wins. Reject endpoint drift on retry, second writes and file repinning, with zero wrong egress.

Instruction lesson — Trace late-bound facts through immutability guards at the time the writer will actually run.

- 2026-12-27 open against D1 r1.
- 2026-12-27 [MB-P03-B1-AR2](agent-review-notes.md#mb-p03-b1-ar2) resolved at design level in [D1 r2](logs/MB-P03-B1-D1-r2.md). Lines 5–9 separate the write-once scoped microphone destination from sealed inspection facts. Claim, contention, drift, direct mutation and same-pin controls cover the conflicting guard. Implementation proof pending.

## MB-P03-B1-F02

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P03-B1-D1 r1](logs/MB-P03-B1-D1-r1.md) · /home/mh/dev/openbot main · 03371f90e0e1bed241fa489c3086c0e6f7f818ecc982fb3c253e8787cd52d4ab. [MB-P03-B1-AR1](agent-review-notes.md#mb-p03-b1-ar1).

**High · actionable writer and cleanup ownership.** D1 r1 lines 9–10,23–26,32,36 widen the attempt envelope beyond the current audio_chunk-only constraint at migration 25426–25442. P02 recording.rs:589–645,680–696,874–882 treats every capability without a referencing chunk as a detached capture, including during transcribing. A concurrent capture recovery job could cancel a live export session or fail to decrypt it. The existing purge path selects every settled key and only commits cancellation progress (645–707). The sealed ledger guard at 25616–25644 also blocks failed-session cleanup absent deletion. Specify disjoint live-writer and cleanup ownership across capture, export, supersession, success, failure expiry and deletion, including current-policy reaping under 04B. Exercise simultaneous detached capture recovery and blocked export, failed recovery before and after the deadline, and winning JSON, Markdown and retained audio surviving chunk cleanup. Preserve unsettled remote obligations per MB-C001.

Instruction lesson — Recheck negative selectors and cleanup owners when introducing new values into a shared ledger.

- 2026-12-27 open against D1 r1.
- 2026-12-27 [MB-P03-B1-AR2](agent-review-notes.md#mb-p03-b1-ar2) resolved at design level in [D1 r2](logs/MB-P03-B1-D1-r2.md). Lines 11–17 restrict both positive and negative capture queries to chunk attempts. Export ownership, adoption, disposal, retirement, recovery deadline and P04 takeover now distinguish live and superseded objects. The blocked export race checks the previous selector hazard. Implementation proof pending.

## MB-P03-B1-F03

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P03-B1-D1 r1](logs/MB-P03-B1-D1-r1.md) · /home/mh/dev/openbot main · 03371f90e0e1bed241fa489c3086c0e6f7f818ecc982fb3c253e8787cd52d4ab. [MB-P03-B1-AR1](agent-review-notes.md#mb-p03-b1-ar1).

**High · actionable canonical data custody.** D1 r1 lines 14–18 and 33–35 describe guarded messages, attachments and run derivatives, but omit a second persisted copy of the title, speaker header and viewer link. src/application/use_cases/thread/ingest/canonical.rs:48–54,169–179 clones text into raw email metadata. src/adapters/persistence/thread/inbound.rs:975–981,1271–1273,1328–1329 and thread/email_metadata.rs:75–100 write it. thread/message.rs:401–447 hashes raw text for email. A new thread also persists subject at inbound.rs:854–864. A guard on the message body or attachment alone leaves an untracked raw copy, and changing the raw copy can alter replay identity. Specify which values can persist, how current authority and revocation cover each projection including thread subject, and what 04B must reconcile. Inspect actual stored rows on Desk and Room ingress with sensitive markers, replay and revoke, proving no stale projection or second message. D2, D5 and 03B step 4 apply.

Instruction lesson — Trace internal protocol extensions and denormalized display fields even when a quiet message has no delivery.

- 2026-12-27 open against D1 r1.
- 2026-12-27 [MB-P03-B1-AR2](agent-review-notes.md#mb-p03-b1-ar2) resolved at design level in [D1 r2](logs/MB-P03-B1-D1-r2.md). Lines 19–23 keep generic subject, body, raw metadata and filename free of sensitive markers and bind the authorized dynamic summary to a durable publication digest. Storage and revocation tests distinguish late release, tampering and ordinary notes. Implementation proof pending.

## MB-P03-B1-F04

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P03-B1-D1 r1](logs/MB-P03-B1-D1-r1.md) · /home/mh/dev/openbot main · 03371f90e0e1bed241fa489c3086c0e6f7f818ecc982fb3c253e8787cd52d4ab. [MB-P03-B1-AR1](agent-review-notes.md#mb-p03-b1-ar1).

**High · actionable egress and verification.** D1 r1 lines 15–16 allow selection to become ready on PublishWorkflow and later reuse company policy. That leaves the second D4 meeting-policy check ambiguous. src/application/workflow/trigger_admission.rs:220–236,365–389 uses a distinct external-trigger policy with an always-live default. src/application/meetings/ports.rs:347–359 owns the meeting effect policy. The mappings at 32–36 have STT denials but no decisive policy change between selection and admission or readiness and retrieval. Specify the current meeting policy gate per attempt, including deferred work, independent of binding revision and external policy. Test initial allow then deny or lookup error with the binding still valid. Assert zero fetch or run/first job as appropriate, safe refusal or bounded retry of the original selection, no retroactive selection, and cleanup remains possible.

Instruction lesson — Use a current, independently controlled policy for each effect boundary across durable delays.

- 2026-12-27 open against D1 r1.
- 2026-12-27 [MB-P03-B1-AR2](agent-review-notes.md#mb-p03-b1-ar2) resolved at design level in [D1 r2](logs/MB-P03-B1-D1-r2.md). Lines 25–29 require meeting policy at readiness and fetch, selection and admission, including retry. The tests vary policy while keeping valid binding scope, and check denial, deferral, successful retry and cleanup independently. Implementation proof pending.

## MB-P03-B1-F05

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P03-B1-D1 r1](logs/MB-P03-B1-D1-r1.md) · /home/mh/dev/openbot main · 03371f90e0e1bed241fa489c3086c0e6f7f818ecc982fb3c253e8787cd52d4ab. [MB-P03-B1-AR1](agent-review-notes.md#mb-p03-b1-ar1).

**Medium · actionable transcript metadata contract.** D1 r1 line 8 requires trusted times and duration and line 32 compares matching metadata. No remote authority or missing-data semantics are specified. The shared DTO at src/application/meetings/ports.rs:235–245 has only language and segments with optional timing. meeting_sessions at migration 25320–25355 has nullable duration. transitions.rs:164,610–617 stamps dispatch and confirmation processing time, which can include a waiting room and delayed readiness. 03A lines 24–29,50–55 and 03B lines 83–91 require consistent canonical and publication metadata. Pin the source and uncertainty of each time and duration across JSON, Markdown, summary and trigger so delayed callback or retry timing cannot become a fabricated measurement. Cover remote Ready with absent segment times, delayed confirmation, an authoritative out-of-bounds case and deterministic exports on replay.

Instruction lesson — Distinguish lifecycle observation time from authoritative media time before fixing the durable schema.

- 2026-12-27 open against D1 r1.
- 2026-12-27 [MB-P03-B1-AR2](agent-review-notes.md#mb-p03-b1-ar2) resolved at design level in [D1 r2](logs/MB-P03-B1-D1-r2.md). Lines 31–35 preserve unknown absolute times and durations as null across all consumers and validate exact inspected file timing. Delayed Ready and one-millisecond mismatch controls isolate the media authority. Implementation proof pending.

## MB-P03-B1-F06

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P03-B1-D1 r1](logs/MB-P03-B1-D1-r1.md) · /home/mh/dev/openbot main · 03371f90e0e1bed241fa489c3086c0e6f7f818ecc982fb3c253e8787cd52d4ab. [MB-P03-B1-AR1](agent-review-notes.md#mb-p03-b1-ar1).

**Medium · actionable recovery and concurrency verification.** D1 r1 lines 24–26,32–36 promise at most one live heavy operation per company, bounded occupancy, recovery and fair scheduling. The delayed STT race concerns two owners of one job. It cannot catch two distinct jobs for one tenant running together, or a full batch of exhausted or blocked work starving another tenant as prohibited by README D3 and src/application/AGENTS.md:79–83. The mapping also omits 03C exit deletion while STT still holds the request and a requester recovery read. Map competing distinct jobs and companies, a full poison batch and abandoned leases to observable limits, progress, independent sweep and cleanup. Map deletion during a delayed send to actual cancellation, no late artifacts or handoff and preserved reconciliation, and test the verified requester recovery path versus peer and corrupt bytes.

Instruction lesson — A single-job lease race cannot prove scheduling fairness, tenant occupancy or cancellation of a transmitted request.

- 2026-12-27 open against D1 r1.
- 2026-12-27 [MB-P03-B1-AR2](agent-review-notes.md#mb-p03-b1-ar2) resolved at design level in [D1 r2](logs/MB-P03-B1-D1-r2.md). Lines 37–41 define per-company serialization and process slots, fairness and paced recovery. Distinct-job, poison-page, delayed deletion and bounded requester recovery checks include cancellation and the ambiguous remote disposition. Implementation proof pending.

## MB-P03-B1-F07

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P03-B1-D1 r1](logs/MB-P03-B1-D1-r1.md) · /home/mh/dev/openbot main · 03371f90e0e1bed241fa489c3086c0e6f7f818ecc982fb3c253e8787cd52d4ab. [MB-P03-B1-AR1](agent-review-notes.md#mb-p03-b1-ar1).

**Medium · actionable sample verification.** D1 r1 lines 19 and 35 plan a scripted accepted-mail replay and approval checks. They omit the permitted and absent CRM branches and uncertain CRM reconciliation, the invalid agent-output path and identification of truncated input to the reviewer in 03B lines 130–152. A mail-only sample could pass all named assertions. Map the literal sample with authorized CRM scope and without it to destination, write-count and unknown-outcome assertions. Show an invalid or undeclared output never reaches an effect, and a clipped input is visibly identified at the actual decision. Keep CRM reconciliation distinct from delivery receipts.

Instruction lesson — Exercise independent external effects and the review evidence each branch actually produces.

- 2026-12-27 open against D1 r1.
- 2026-12-27 [MB-P03-B1-AR2](agent-review-notes.md#mb-p03-b1-ar2) resolved at design level in [D1 r2](logs/MB-P03-B1-D1-r2.md). Lines 43–47 separate authorized CRM write and unknown reconciliation from reviewed email, with explicit skip, invalid agent-output refusals and a multibyte truncation indication exercised in the literal sample preview. Implementation proof pending.

## MB-P03-B1-F08

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 reopened architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P03-B1-AR3](agent-review-notes.md#mb-p03-b1-ar3) · [MB-P03-B1-D1 r3](logs/MB-P03-B1-D1-r3.md) · /home/mh/dev/openbot main · ead45b063058f150b1a606e0141da017abae3157cc63ff596ccf4751f536a43e.

**High · actionable shared binding contract and verification.** D1 r3 lines 5 and 11–12 cover direct configuration and admission but omit Blueprint and the workflow authoring preview. src/application/blueprint/plan/bindings.rs:333–336,397–416,481–532,878–891 treats every missing slot as a refusal and requires equal live and declared lengths. A portable procedure with an absent optional HTTP resource would therefore be refused at Blueprint creation or a later unrelated change while direct configuration succeeds. src/adapters/http/pages/workflow_authoring/preview.rs:312–329 explicitly promises a resource for every slot and bindings.rs:529–589 renders indistinguishable controls. src/AGENTS.md:121–134 requires shared validation across entry points and preview/commit parity. Root AGENTS requires accurate UI copy. Account for the new contract in Blueprint creation, update, carried and published procedure preview and apply, plus the authoring preview and form. Demonstrate omitted optional HTTP succeeds for creation and preserved live selections, optional-only removal works, and absent required, undeclared, wrong-kind or unauthorized replacements still fail. Include an undeclared name substituting for an absent optional slot at unchanged cardinality and verify the actual UI reports the two kinds of requirement. No change to CRM/mail authority requested.

Instruction lesson — Trace the resource declaration into alternate binding writers and the user-visible preview before changing shared cardinality. Existing repository guidance explicitly covers this case.

- 2026-12-27 open against D1 r3.
- 2026-12-27 [MB-P03-B1-AR4](agent-review-notes.md#mb-p03-b1-ar4) resolved at design level in [D1 r4](logs/MB-P03-B1-D1-r4.md) lines 5–13 at ead45b063058f150b1a606e0141da017abae3157cc63ff596ccf4751f536a43e. A common named-slot check covers direct and Blueprint writers and preserved live selections. The mapping distinguishes absent from explicitly empty configuration and tests same-count substitution, carried and published procedures, authority changes between preview and apply, UI labels and actual form activation. Runtime admission and effect authorization remain governed by r3. Implementation proof pending.

## MB-P03-B1-F09

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · 4c5695a07bf94594bfaa93628ef0f3871e757881785ad16673c5781e4ce695c6. [MB-P03-B1-R1](agent-review-notes.md#mb-p03-b1-r1). [Evidence](logs/MB-P03-B1-R1.evidence.json).

**Critical · actionable 03B workflow isolation.** migrations/20260817000000_init_schema.sql:25952–25972 compares (run.company_id,run.id)=(tenant,run_id) in the presence of witness.run_id. PostgreSQL resolves run_id to the witness column. The requested run ID is ignored. [Isolated production SQL](logs/MB-P03-B1-R1-review-scope.sql) with one inaccessible root, one child and one independent sibling [returned true / false for has_publication / live on all three](logs/MB-P03-B1-R1-review-scope.txt). This wrongly suppresses unrelated memory and agent history as soon as any publication exists, and one revoked or erased meeting blocks unrelated claims, decisions, delivery and projections. With default viewer the matched run supplies the actor, also defeating the intended child actor check. See workflow/lease_claim.rs:20, lease.rs:390,536, decisions.rs:1071, message_receipts.rs:453, agent_history/selection_*.sql and persistence/memory/deliveries.rs:133–150. Disambiguate both functions and prove live and revoked root, differing child actor, sibling with its own meeting and unassociated sibling in one tenant. Exercise real ordinary claims, history and delivery with the revoked meeting still present.

Instruction lesson — For dependency predicates include an unrelated healthy row in the same scope as a denied row.

- 2026-12-27 open against MB-P03-B1-R1.
- 2026-12-27 [MB-P03-B1-R2](agent-review-notes.md#mb-p03-b1-r2) · 9ce83d161f0ea60e1a1ff87e03655d8cc42c5d7a975875cd312b226ce7d38fe2. Fixed. Migration:25956–25991 uses positional parameters in both functions and the requested actor by default. [Independent selector replay](logs/MB-P03-B1-R2-review-positional.txt) retained ordinary and other-meeting access after revocation while denying the child with a different actor. Ordinary claim, mail and memory tests and [native history](logs/MB-P03-B1-R2-native-history.txt) exercise consumers.

## MB-P03-B1-F10

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · 4c5695a07bf94594bfaa93628ef0f3871e757881785ad16673c5781e4ce695c6. [MB-P03-B1-R1](agent-review-notes.md#mb-p03-b1-r1). [Evidence](logs/MB-P03-B1-R1.evidence.json).

**High · actionable 03B current binding authority.** D1 r1:15,18 requires exact revision and active authority before effects and through queued delivery. workflow/admission.rs:536–570 verifies binding configuration, state and trigger at admission. workflow/meeting_trigger.rs:83–104 can then disable or replace the trigger. workflow/lease_claim.rs:20–42 loads the saved binding, meeting_trigger.rs:143–158 checks publication access and message_receipts.rs:445–460 reuses only the run publication test. The SQL at migration:25928–25972 does not compare any selected binding or trigger revision. A meeting run admitted before a revocation or replacement can proceed against obsolete configuration, including a previous approved recipient. phase_three_publication_tests.rs:359–386 disables before admission. The live sample revokes a connector, a different authority. Enforce current selected authorization at first effect and before queued disclosure and handle revocation durably. Replay trigger disable/re-enable, configuration and activation changes after admission, at review and after queuing before provider I/O. Preserve already accepted effect reconciliation and ordinary workflow behavior.

Instruction lesson — Trace independent configuration authorities beyond admission into the last disclosure check.

- 2026-12-27 open against MB-P03-B1-R1.
- 2026-12-27 [MB-P03-B1-R2](agent-review-notes.md#mb-p03-b1-r2) · 9ce83d161f0ea60e1a1ff87e03655d8cc42c5d7a975875cd312b226ce7d38fe2. Fixed. workflow/admission.rs:366–386 records the selected publication run atomically. Migration:25976–25988 now verifies active state, configuration and trigger revisions. Checked callers in lease, activation, polling, maintenance, wait_commit, management, decision and delivery. The live sample replaces the trigger before the first effect, cycles activation during review and changes configuration after queueing. It also reconciles accepted mail under the scoped resource check. The [reopening control](logs/MB-P03-B1-R2-reopen.txt) and action_reconciliation/delivery.rs and settlement.rs distinguish evidence of a past send from permission to continue.

## MB-P03-B1-F11

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · 4c5695a07bf94594bfaa93628ef0f3871e757881785ad16673c5781e4ce695c6. [MB-P03-B1-R1](agent-review-notes.md#mb-p03-b1-r1). [Evidence](logs/MB-P03-B1-R1.evidence.json).

**High · actionable 03B quiet transcript history.** 03B lines 80–92,124–129,158–163 and D1 r1:8,17 require readable transcript content through context.history for future questions. Migration:25974–25989 renders only title, duration, labels and the words Transcript attached. workflow/history_reader.rs:146–205 returns that text with no excerpt or attachment access. workflow/meeting_trigger.rs:143–158 restricts the distinct context.meeting read to that exact meeting.completed source. phase_three_publication_tests.rs:415–432 asserts the actual discussion only on this separate step. Provide bounded transcript content and authorized longer access from ordinary later history with current lineage and level, no raw canonical copy. Demonstrate a unique discussion marker via context.history in an ordinary later run, multibyte bounds, unrelated note exclusion, and no release after revoked access or tombstone.

Instruction lesson — Assert the requested value in the exact requested reader.

- 2026-12-27 open against MB-P03-B1-R1.
- 2026-12-27 [MB-P03-B1-R2](agent-review-notes.md#mb-p03-b1-r2) · 9ce83d161f0ea60e1a1ff87e03655d8cc42c5d7a975875cd312b226ce7d38fe2. Fixed. workflow/history_reader.rs:185–247,255–306 registers the exact returned membership and inherited origins, then checks the lease. application/workflow/history.rs:134–203 verifies capped private bytes, marks truncation, includes the Markdown reference and checks authority again. The ordinary history and release tests exercise a discussion marker, unrelated note exclusion, a delayed read and pending delivery across deletion.

## MB-P03-B1-F12

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · 4c5695a07bf94594bfaa93628ef0f3871e757881785ad16673c5781e4ce695c6. [MB-P03-B1-R1](agent-review-notes.md#mb-p03-b1-r1). [Evidence](logs/MB-P03-B1-R1.evidence.json).

**High · actionable 03C tenant fairness.** meetings/media.rs:146–190 chooses a company using EXISTS, then separately skips locked jobs only within that company. When its sole eligible job is locked the company stays first, its claim timestamp stays unchanged and every tick returns empty. [Production query replay](logs/MB-P03-B1-R1-review-claims.py) [observed two empty ticks while a direct claim for the other company succeeded](logs/MB-P03-B1-R1-review-claims.txt). The busy-company case in phase_three_media_tests.rs:833–939 holds a live lease, which the first query excludes. D1 r2:39–41 explicitly requires an eligible locked row. Permit another tenant to progress under a bounded scan while preserving the one-heavy-job company guard and process limit. Hold an actual due job row lock across consecutive real worker ticks, check service of the other company and recovery on unlock.

Instruction lesson — Exercise row locks and active leases independently.

- 2026-12-27 open against MB-P03-B1-R1.
- 2026-12-27 [MB-P03-B1-R2](agent-review-notes.md#mb-p03-b1-r2) · 9ce83d161f0ea60e1a1ff87e03655d8cc42c5d7a975875cd312b226ce7d38fe2. Still open · High. A single locked tenant now passes the two-tick test. meetings/media.rs:45,147–164,190–200 resets the exclusion list on each call and rolls back every unsuccessful selection without advancing the order. [Extended replay](logs/MB-P03-B1-R2-review-claims.py) using the exact current SQL [showed two consecutive scans of the same 32 locked tenants](logs/MB-P03-B1-R2-review-claims.txt) with tenant 33 still ready and directly claimable. This can continue until unlock or the ten-minute job retirement threshold. Ensure bounded progress across calls when the entire scan is busy, preserving per-company exclusion and process limits. Hold exactly MAX_MEDIA_COMPANY_SCAN due job rows across real consecutive ticks and require the healthy tenant behind them to progress before release. Check recovery on unlock and continued fairness under competing claims. Lesson — repeat a locked-page control beyond the scan bound.
- 2026-12-27 [MB-P03-B1-R3](agent-review-notes.md#mb-p03-b1-r3) · 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. Fixed. application/meetings/transcription.rs:180–246 serializes the shared scan position during the claim only. persistence/meetings/media.rs:140–214 advances after a busy tenant and retains the timestamp and company ordering across a full 32-company page. A successful claim or end of scan resets the position. [Independent SQL replay](logs/MB-P03-B1-R3-review-claims.txt) confirmed progress to tenant 33 during both null and populated timestamp controls. [Independent worker rerun](logs/MB-P03-B1-R3-review-targeted.txt) passed phase_three_recording_worker_tests.rs:4–100. The first 32 jobs retained zero attempts until unlock. Two concurrent steps then processed the earliest two companies. Existing one-company and occupancy controls passed in the retained 21 tests.

## MB-P03-B1-F13

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · 4c5695a07bf94594bfaa93628ef0f3871e757881785ad16673c5781e4ce695c6. [MB-P03-B1-R1](agent-review-notes.md#mb-p03-b1-r1). [Evidence](logs/MB-P03-B1-R1.evidence.json).

**High · actionable 03B publication exhaustion.** meetings/publication.rs:296–307 increments attempts on claim, excluding 16 or more on later claims. Lines 99–104,399–428 only settle while the lease is live. application/meetings/publication.rs:121–132 has no expired-final-lease path. [Production query replay](logs/MB-P03-B1-R1-review-claims.py) [confirmed the expired sixteenth lease remained leased on both subsequent ticks](logs/MB-P03-B1-R1-review-claims.txt). A crash after canonical publication with pending admission now strands that work. Even normal exhaustion marks the job failed while leaving dependent selections pending. Settle or reconcile exhausted claims and their per-binding outcomes durably under the current generation, including admission committed before settlement. Test last-claim loss before and after canonical commit and admission, preserving exactly one message and at most one run per selected binding.

Instruction lesson — A claim limit needs a recovery transition after the final lease expires.

- 2026-12-27 open against MB-P03-B1-R1.
- 2026-12-27 [MB-P03-B1-R2](agent-review-notes.md#mb-p03-b1-r2) · 9ce83d161f0ea60e1a1ff87e03655d8cc42c5d7a975875cd312b226ce7d38fe2. Fixed. meetings/publication.rs:299–327,424–519 reconciles expired final leases, preserving admitted work and refusing unresolved selections on exhaustion. phase_three_publication_recovery_tests.rs:4–154 covers three crash positions, repeat ticks, exact receipts, counts and pre-commit deletion.

## MB-P03-B1-F14

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · 4c5695a07bf94594bfaa93628ef0f3871e757881785ad16673c5781e4ce695c6. [MB-P03-B1-R1](agent-review-notes.md#mb-p03-b1-r1). [Evidence](logs/MB-P03-B1-R1.evidence.json).

**High · actionable 03A export cleanup retries.** meetings/media.rs:849–863 claims expired retire_exports jobs without checking attempts. Lines 877–890 can fail opening a saved envelope. application/meetings/transcription.rs:592–616 propagates this and settlement failures before finish_export_cleanup. The no-progress bound at media.rs:932–959 is therefore bypassed on every retry for a persistent opening error or repeated worker loss. Bound no-progress retries across expired ownership and failed preparation, keep exact unresolved evidence and protect live or winning objects. Replay a persistent capability-open failure and an expired final claim via the worker. Verify pacing, explicit exhaustion, durable unresolved rows and progress for unrelated cleanup.

Instruction lesson — Include preparation failures and abandoned leases in the same bounded recovery proof as storage errors.

- 2026-12-27 open against MB-P03-B1-R1.
- 2026-12-27 [MB-P03-B1-R2](agent-review-notes.md#mb-p03-b1-r2) · 9ce83d161f0ea60e1a1ff87e03655d8cc42c5d7a975875cd312b226ce7d38fe2. Fixed. meetings/media.rs:859–904,972–1005 reconciles exhausted expired leases and caps fresh claims. application/meetings/transcription.rs:596–622 finishes cleanup even after preparation errors. phase_three_recording_worker_tests.rs:205–375 covers inaccessible capabilities, interrupted settlement, terminal outcomes, unaffected work and winning digest integrity.

## MB-P03-B1-F15

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · 4c5695a07bf94594bfaa93628ef0f3871e757881785ad16673c5781e4ce695c6. [MB-P03-B1-R1](agent-review-notes.md#mb-p03-b1-r1). [Evidence](logs/MB-P03-B1-R1.evidence.json).

**Medium · actionable 03A language validation.** application/meetings/ports.rs:250–263 accepts ASCII letters, digits and hyphens. transcript.rs:150–159 allows a lone x, en-a and en-x because it only measures subsequent nonempty parts. These incomplete private-use or extension tags reach the canonical artifact, violating valid language in 03A:50 and D1 r1:8. Validate the supported language-tag grammar and test malformed and valid language, region, script, extension and private-use cases through normalization, including no commit on invalid input.

Instruction lesson — Use structural negative controls for identifiers with multiple parts.

- 2026-12-27 open against MB-P03-B1-R1.
- 2026-12-27 [MB-P03-B1-R2](agent-review-notes.md#mb-p03-b1-r2) · 9ce83d161f0ea60e1a1ff87e03655d8cc42c5d7a975875cd312b226ce7d38fe2. Fixed. application/meetings/transcript.rs:222–312 validates structure including incomplete language extensions and private use, duplicate variants and singletons. phase_three_recording_worker_tests.rs:379–416 and normalizer tests distinguish valid tags and malformed inputs with no invalid export.

## MB-P03-B1-F16

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · 4c5695a07bf94594bfaa93628ef0f3871e757881785ad16673c5781e4ce695c6. [MB-P03-B1-R1](agent-review-notes.md#mb-p03-b1-r1). [Evidence](logs/MB-P03-B1-R1.evidence.json).

**High · actionable 03B literal sample timeout.** samples/meeting-followup-review.json:236–237 uses /run/deadline for the review and lines 305,557–570 declare a distinct expired outcome. workflow/decisions.rs:218 caps the wait at that same run deadline. workflow/wait_commit.rs:109–112 retires an overdue run before processing the decision, and maintenance.rs:30,58–80 produces workflow.run_deadline. There is no live interval for the sample's expired route. The [evidence](logs/MB-P03-B1-R1.evidence.json) explicitly leaves literal expiry unexercised. Make the promised outcome reachable or align the declared terminal behavior with the actual timeout contract. Run the literal sample through real wait expiry, assert the visible terminal result, no CRM or mail attempt and no late approval release.

Instruction lesson — Prove a graph route through the actual owner when two deadlines compete.

- 2026-12-27 open against MB-P03-B1-R1.
- 2026-12-27 [MB-P03-B1-R2](agent-review-notes.md#mb-p03-b1-r2) · 9ce83d161f0ea60e1a1ff87e03655d8cc42c5d7a975875cd312b226ce7d38fe2. Fixed. The literal sample removed the unreachable expired route and uses the native run timeout. phase_three_live_sample_tests.rs:503–507,641–670,868–893 checks deadline equality, run_deadline_expired, failed run, expired wait, late approval refusal and no provider dispatch.

## MB-P03-B1-F17

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · 4c5695a07bf94594bfaa93628ef0f3871e757881785ad16673c5781e4ce695c6. [MB-P03-B1-R1](agent-review-notes.md#mb-p03-b1-r1). [Evidence](logs/MB-P03-B1-R1.evidence.json).

**Medium · actionable 03A contract verification.** D1 r1:32 and 03A exit require matched provider normalization and three recovery boundaries. The [evidence](logs/MB-P03-B1-R1.evidence.json) leaves managed versus self-hosted output unexercised. phase_three_media_tests.rs:146–188 drops a first storage acknowledgement, injects a BEFORE UPDATE rollback and then observes a normal success followed by an empty tick. This does not lose the completion acknowledgement after durable commit. Exercise matching authorized metadata and wire content through both real drivers and the common worker, compare exact exports and digests, and interrupt after commit before acknowledgement. Confirm no second fetch, completion, purge intent or publication. Include matching STT content with only source-specific differences and the promised segment, speaker, aggregate and encoded-size boundary assertions.

Instruction lesson — Separate pre-commit rollback, post-commit loss and ordinary repeated polling in evidence.

- 2026-12-27 open against MB-P03-B1-R1.
- 2026-12-27 [MB-P03-B1-R2](agent-review-notes.md#mb-p03-b1-r2) · 9ce83d161f0ea60e1a1ff87e03655d8cc42c5d7a975875cd312b226ce7d38fe2. Fixed. phase_three_remote_media_tests.rs:4–144,150–252 compares both provider exports, hashes and microphone segment content. The commit proxy drops the backend completion acknowledgement after commit and the test checks durable state, retry and fetch count. The targeted canonical limit and malformed response checks passed.

## MB-P03-B1-F18

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · 4c5695a07bf94594bfaa93628ef0f3871e757881785ad16673c5781e4ce695c6. [MB-P03-B1-R1](agent-review-notes.md#mb-p03-b1-r1). [Evidence](logs/MB-P03-B1-R1.evidence.json).

**High · actionable 03B protected projections and release verification.** D1 r1:33–35 and r2:21–23 require actual attachment and derivative surfaces. phase_three_publication_tests.rs:341–354,597–626 asserts generic placeholder rows and removes a Room member before a second timeline lookup. phase_three_live_sample_tests.rs:839–872 tombstones during CRM. These do not exercise the standard attachment operation in ui_attachments.rs:109–146, a stale storage result, or late disclosure from inherited work. Test an authorized exact Markdown download, wrong company/message, lost roster or clearance and tombstone before and during the private read. Require no late bytes. Check deletion before publication commit, read, approval and already queued delivery, including protected preview, child and ordinary history-derived outputs and unrelated live controls. Verify no unguarded memory or native history copy and preserve previously accepted receipts.

Instruction lesson — A timeline containing attachment metadata does not establish safety of the byte reader or later effects.

- 2026-12-27 open against MB-P03-B1-R1.
- 2026-12-27 [MB-P03-B1-R2](agent-review-notes.md#mb-p03-b1-r2) · 9ce83d161f0ea60e1a1ff87e03655d8cc42c5d7a975875cd312b226ce7d38fe2. Fixed. Inspected phase_three_attachment_tests.rs:114–291 for exact successful byte count/hash, wrong scope, roster, clearance and tombstone during copied reads with storage counters. Publication recovery, child wait, ordinary release, memory, native history and live review/queued cancellation tests exercise the separate derivative and dispatch paths.

## MB-P03-B1-F19

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · 4c5695a07bf94594bfaa93628ef0f3871e757881785ad16673c5781e4ce695c6. [MB-P03-B1-R1](agent-review-notes.md#mb-p03-b1-r1). [Evidence](logs/MB-P03-B1-R1.evidence.json).

**High · actionable 03C policy and competing-worker verification.** 03C:201–224 and D1 r1:36 require fail-closed audio and STT boundaries and complete publication after a stalled response. phase_three_media_tests.rs:261–684 uses permitting policies, while lines 684–728 vary remote retrieval. Lines 516–563 verify winning private exports and upstream outcomes without counting one shared message and binding run. Add transcription-specific deny and lookup-error controls and revoke requester access before read and before send, asserting guarded read counts and zero STT egress. Exercise the active sandbox policy where available. Replay lease loss on a shared sealed session with a live binding through late response release and assert one committed manifest, publication and run. Cover last-chunk versus independent sweep, bounded missing-object and cleanup retry, revocation during requester recovery, startup gating and supervised stop per D1 r1:36 and r2:41, or link exact existing executed assertions.

Instruction lesson — Vary one authority at a time on the same production path and follow the winning work to the last durable output.

- 2026-12-27 open against MB-P03-B1-R1.
- 2026-12-27 [MB-P03-B1-R2](agent-review-notes.md#mb-p03-b1-r2) · 9ce83d161f0ea60e1a1ff87e03655d8cc42c5d7a975875cd312b226ce7d38fe2. Partially fixed · Medium remaining verification gap. phase_three_recording_worker_tests.rs:117–202,526–660 and phase_three_media_tests.rs:255–262,410–481 now exercise STT policy denial and lookup errors, removed requesters before and during read, delayed recovery, stop, sweep against a final chunk, cleanup retry and a single winning manifest, message and run. The unavailable authoritative sandbox case is documented. The requested missing-object proof remains absent from the mapping, actual tests and executed evidence. phase_three_media_tests.rs:319–350 corrupts present bytes, while lines 526 onward exhaust provider calls. Neither exercises absent private bytes through application/meetings/transcription.rs:475–487,512–524. Remove or withhold the exact sealed chunk while retaining verified DB facts. Assert paced retry with zero STT, restoration of the same bytes permitting one completion, and bounded permanent absence with retained recovery facts and no publication or invalid download. Link equivalent executed evidence if already present. Lesson — distinguish storage absence from integrity failure and provider failure.
- 2026-12-27 [MB-P03-B1-R3](agent-review-notes.md#mb-p03-b1-r3) · 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. Fixed. [Independent worker rerun](logs/MB-P03-B1-R3-review-targeted.txt) passed phase_three_media_tests.rs:361–541. Removing only the verified private chunk deferred retry with no STT or publication. Exact restoration completed one manifest, publication and run. Six missing reads exhausted the second job, preserving sealed and verified facts with zero additional STT calls and no recovery bytes. Prior R2 authority, competing worker, cleanup, sweep and recovery controls still pass in the [current targeted run](logs/MB-P03-B1-R3-targeted.txt). Active company sandbox testing remains unavailable as previously documented.

## MB-P03-B1-F20

2026-12-27 · implement-astra-reviewed-2-3 · p03 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · 4c5695a07bf94594bfaa93628ef0f3871e757881785ad16673c5781e4ce695c6. [MB-P03-B1-R1](agent-review-notes.md#mb-p03-b1-r1). [Evidence](logs/MB-P03-B1-R1.evidence.json).

**Medium · actionable 03B optional HTTP portability verification.** D1 r3:9–13 and r4:9–13 require both editor-published and carried procedures, including optional-only removal and preserve behavior. [TASK](TASK.md) and [evidence](logs/MB-P03-B1-R1.evidence.json) explicitly describe the published case as required-slot only. The carried transitions and direct mixed form test leave the compiled published optional flag unproven through Blueprint. Replay a real editor-published optional-only source through plan, preview, apply, preserve and explicit removal, checking the exact map and current authority. Include wrong-kind or substituted names, activation refusal after authority change, and the required-slot control. Link actual assertions for incompatible pinned-child optionality and invalid non-HTTP optional declarations.

Instruction lesson — Exercise each independent procedure resolver with the changed resource shape.

- 2026-12-27 open against MB-P03-B1-R1.
- 2026-12-27 [MB-P03-B1-R2](agent-review-notes.md#mb-p03-b1-r2) · 9ce83d161f0ea60e1a1ff87e03655d8cc42c5d7a975875cd312b226ce7d38fe2. Fixed. blueprint_portability_tests.rs:993–1212 exercises both editor-published and carried procedures, actual optional-only map changes, refusal controls and revoked activation. workflow/publication/tests.rs:311–340 tests both child incompatibilities and disallowed optional MCP. The executed selection includes direct mixed-slot form, preview and existing required checks.
