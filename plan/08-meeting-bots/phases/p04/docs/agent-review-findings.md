# MB-P04 independent findings

## MB-P04-B1-F01

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P04-B1-D1 r1](logs/MB-P04-B1-D1-r1.md) · /home/mh/dev/openbot main · 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. [MB-P04-B1-AR1](agent-review-notes.md#mb-p04-b1-ar1).

**High · actionable 04B calendar deletion and replay.** D1 r1:16,19 requires obsolete schedule metadata scrubbed while retaining a minimal deletion receipt. There is no disposition for the identity consulted by the next calendar scan. src/adapters/persistence/meetings/calendar.rs:922–1009 matches (company, rule, calendar, occurrence), recreates a fresh session on absence and can update eligibility on a fenced scheduled row even when the session UPDATE matched zero. Migration:25722–25736 uses raw calendar/event identifiers. Removing that record can cause another dispatch of the very scheduled meeting just deleted. Specify how the D5 fence persists for replay and moved occurrences without retaining prohibited schedule data, and how in-flight sync and dispatch revalidation see it. Race a selected scheduled occurrence and deletion with a stale scan, repeat a complete scan after erasure and move the same occurrence. Require no new session, restored scheduling metadata or dispatch while another occurrence still schedules. Check the same replay property for manual admission receipts at admission.rs:340–355.

Instruction lesson — For source erasure, trace the key used by the next automatic admission as well as late work on the old session.

- 2026-12-27 open against D1 r1.
- 2026-12-27 [MB-P04-B1-AR2](agent-review-notes.md#mb-p04-b1-ar2) resolved at design level in [D1 r2](logs/MB-P04-B1-D1-r2.md) at 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. Lines 7–37 preserve occurrence suppression through alias normalization, moved instances and rule replacement. Stale sync, dispatch and altered manual replay have explicit current-scope controls. The neighboring eligible occurrence remains a positive control. Implementation proof pending.

## MB-P04-B1-F02

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P04-B1-D1 r1](logs/MB-P04-B1-D1-r1.md) · /home/mh/dev/openbot main · 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. [MB-P04-B1-AR1](agent-review-notes.md#mb-p04-b1-ar1).

**High · actionable 04B memory provenance.** D1 r1:24 depends on exact service provenance edges to reach all indexed descendants. services/memory/src/adapters/postgres/memory.rs:974–1048 correct_once deletes and replaces observation_links. Lines 1087–1089 and services/memory/migrations/0001_init.sql:368–386 allow deleting the parent and cascading away the child's link. A copy made from the old revision can survive after either change and be unreachable at tombstone time. Specify how attribution remains complete through corrections, parent deletion, retention, generation settlement and multi-source copies, or which transitions are refused. Prove an indexed child and grandchild derived before parent correction and parent deletion cannot survive exact erasure or reappear through generation/index retry. Keep an unrelated source and its indexed content readable. Require exact tenant/source acknowledgement only after the actual dependent content is gone.

Instruction lesson — Check mutation and removal of every edge relied upon for a later erasure traversal.

- 2026-12-27 open against D1 r1.
- 2026-12-27 [MB-P04-B1-AR2](agent-review-notes.md#mb-p04-b1-ar2) resolved at design level in [D1 r2](logs/MB-P04-B1-D1-r2.md) at 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. Lines 39–72 attach durable transitive provenance at write and generation acceptance. The mapping includes correction, deleted parent, indexed descendants, mixed sources, late work, missing and replayed acknowledgements and unrelated live controls. Implementation proof pending.

## MB-P04-B1-F03

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P04-B1-D1 r1](logs/MB-P04-B1-D1-r1.md) · /home/mh/dev/openbot main · 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. [MB-P04-B1-AR1](agent-review-notes.md#mb-p04-b1-ar1).

**High · actionable 04B controlled copy inventory and late effects.** D1 r1:23,35 promises a minimal receipt projection and late reconciliation via the existing evidence path while deleting carried content. workflow/action_reconciliation/mod.rs:253–294 restores a full FrozenAction from workflow_action_intents.operation. settlement.rs:175–182 compares the same saved operation. phase_three_sample_reconciliation.rs:61–67 verifies the full CRM request body. Migration:5014–5055,9407 protects these records. Retaining those arguments leaves customer content behind, while overwriting them can make the old operation unverifiable. Define the exact retained, non-content verification inputs and the settlement behavior where a verifier requires erased arguments, including acceptance racing scrub and replies after completion. Include other persisted protected payloads such as workflow_wait_events.payload and immutable workflow_channel_call_results.result (migration:6434–6452,23072–23093) and identify their cleanup or exclusion proof. Verify distinguishable markers disappear through actual stores, inspection, restore and delayed result paths. Exercise accepted-before-ack CRM and mail separately through erasure and late reconciliation without reopened work, duplicate calls or reintroduced content. Include a sibling effect and an unresolved result.

Instruction lesson — Check what the live verifier restores before promising that redacted evidence still authorizes settlement.

- 2026-12-27 open against D1 r1.
- 2026-12-27 [MB-P04-B1-AR2](agent-review-notes.md#mb-p04-b1-ar2) resolved at design level in [D1 r2](logs/MB-P04-B1-D1-r2.md) at 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. Lines 74–117 separate erased evidence from full action restoration. The proposed pre-dispatch fingerprints, verifier/custody revision checks, one-way event and channel result retirement, and late mail and CRM proofs address the full-operation dependency. A content-free unresolved historical effect grants no authority to retry or mark acceptance. Implementation proof pending.

## MB-P04-B1-F04

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P04-B1-D1 r1](logs/MB-P04-B1-D1-r1.md) · /home/mh/dev/openbot main · 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. [MB-P04-B1-AR1](agent-review-notes.md#mb-p04-b1-ar1).

**High · actionable 04A recorder and live disclosure controls.** D1 r1:9–12,31–32 mentions visible limits, progress, duplicate clicks and submitting the current destination. It leaves out automatic capture stop at byte/time caps (README invariant 1), including a delayed final blob or an upload stalled at the cap, and verification of browser restoration of visibility and consent. src/adapters/http/pages/AGENTS.md:21–27 requires live submit-time destination values and restored controls after pageshow and swap. Specify cap enforcement on the device, how outstanding and final slices produce only a verified prefix or cancellation, and how stale permission grants, retry and navigation release tracks. Exercise both caps with actual mounted recorder logic and counted tracks, slow uploads, unsupported media and file-without-microphone. Verify form restoration cannot convert private into shared or reuse an earlier consent, with exact submitted target, stable operation IDs and observable failure/progress. Include same-panel reads finishing out of order and an event between initial render and subscription as required by src/adapters/http/AGENTS.md:47–61.

Instruction lesson — Showing a cap and persisting a server deadline do not demonstrate that device capture stops or that restored controls preserve intent.

- 2026-12-27 open against D1 r1.
- 2026-12-27 [MB-P04-B1-AR2](agent-review-notes.md#mb-p04-b1-ar2) resolved at design level in [D1 r2](logs/MB-P04-B1-D1-r2.md) at 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. Lines 119–147 cover both device caps under stalled delivery, bounded final data and partial disposition, stale permission grants, live visibility and consent restoration, stable retry intent, competing read order and the subscription gap. Implementation proof pending.

## MB-P04-B1-F05

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P04-B1-D1 r1](logs/MB-P04-B1-D1-r1.md) · /home/mh/dev/openbot main · 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. [MB-P04-B1-AR1](agent-review-notes.md#mb-p04-b1-ar1).

**High · actionable 04A–B mutation authority and viewer verification.** D1 r1:30–35 covers many hidden reads and positive shares. The mapping omits decisive valid-foreign-resource controls for each new mutation and nested status surface (src/adapters/http/AGENTS.md:16–26), and does not pin the private/shared DELETE matrix. Exercise authorized requester and shared owner/root-admin delete, private admin and peer refusals, unrelated tenant and operation replay, concurrent duplicate requests, and lost level or membership with no mutation, disclosure or storage work. Distinguish shared deletion authority from content authority. Include protected recorder and failed audio routes for peers, feature-disabled and absent-STT controls, stale grant or lost browser authorization during calendar browse, and calendar selection/share against a valid foreign target or thread. Map viewer search and pagination to escaped hostile labels and turns, all-Unattributed presentation, native Ask navigation and the absence of unauthorized data from the DOM. These are explicit 04A card/exit surfaces and the 05 privacy matrix.

Instruction lesson — Cover actions as well as reads with valid but unauthorized IDs, and inspect actual rendered results.

- 2026-12-27 open against D1 r1.
- 2026-12-27 [MB-P04-B1-AR2](agent-review-notes.md#mb-p04-b1-ar2) resolved at design level in [D1 r2](logs/MB-P04-B1-D1-r2.md) at 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. Lines 149–172 distinguish delete authority from viewing, with valid foreign substitutions and operation replay, delayed browse and byte release, disabled feature paths, peer recovery denials, hostile text, paging and authorized Ask navigation. Implementation proof pending.

## MB-P04-B1-F06

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P04-B1-D1 r1](logs/MB-P04-B1-D1-r1.md) · /home/mh/dev/openbot main · 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. [MB-P04-B1-AR1](agent-review-notes.md#mb-p04-b1-ar1).

**High · actionable 04B provider cleanup, capacity and state coverage.** D1 r1:16,33–34 moves obligations to the new generation and covers a subset of states. It does not specify when capture capacity is released, or how a completed provider purge from the earlier generation avoids a second external operation. admissions reserve against capture_reserved_at (meetings/admission.rs:125–134,824). transitions.rs:431–468 keys leave and purge by generation, so fresh generation alone cannot deduplicate an earlier successful purge. The 04B card requires confirmed exit before capacity release, independent settlement and each source/state. Cover scheduled noncreation, armed unknown dispatch, waiting/in-call, remote transcribing, denied, failed, cancelled and completed with purge already settled, plus local recording, inspecting, transcribing, failed, cancelled and completed with both retention settings. Include a late handle, leave timeout, confirmed departure while purge remains pending, provider purge timeout and exact redrive, with capacity assertions using a competing admission. Require no extra purge after durable success, one audit after all obligations, and no new capture while cleanup is unavailable for either activation path.

Instruction lesson — Recheck original generation receipts and quota ownership independently of a new deletion generation.

- 2026-12-27 open against D1 r1.
- 2026-12-27 [MB-P04-B1-AR2](agent-review-notes.md#mb-p04-b1-ar2) resolved at design level in [D1 r2](logs/MB-P04-B1-D1-r2.md) at 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d. Lines 174–205 retain exact provider effect identity across generations, require authoritative noncreation or departure independently of purge, adopt prior successes and test quota contention, source/state coverage, cleanup readiness, timeout and exact redrive. Implementation proof pending.

## MB-P04-B1-F07

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. [MB-P04-B1-R1](agent-review-notes.md#mb-p04-b1-r1). [Evidence](logs/MB-P04-B1-R1.evidence.json).

**High · actionable 04B teardown correctness.** The accepted teardown barrier in D1 r1 is conditional on finding new unfenced sessions. `src/adapters/persistence/meetings/deletion.rs:638–673` can return pending while `ids` is empty, e.g. a manually fenced meeting still awaiting purge. `company.rs:133–146` commits this result without disabling capture or inserting the barrier. The account loop at deletion.rs:680–717 likewise omits empty or already-fenced owned companies while other work drains, and the init insert guard at 26327–29 checks only the company or the requester. A peer can start a new meeting during an accepted teardown. Protect every affected company durably for the lifetime of pending removal. Reproduce via native manual DELETE followed by company deletion, multi-company account and privacy teardown with a peer, including pending and final retries. [Parent test](logs/author-host-parent-teardown.txt) does not cover this ordering.

Instruction lesson — D1 r1 already requires blocking new admission during staged removal. Test the zero-new-work boundary as well as a fresh batch.

- 2026-12-27 open against MB-P04-B1-R1.
- 2026-12-27 [MB-P04-B1-R2](agent-review-notes.md#mb-p04-b1-r2) at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. Fixed. `meetings/deletion.rs:697–778` installs company guards even for empty or prefenced scopes. `phase_four_tests.rs:906–1011` uses the real parent removal owners and covers repeated pending calls, sibling separation, peer refusal and final deletion. Checked the account staging seam in `user_lifecycle.rs:11–20`. No separate privacy front-end replay claimed.

## MB-P04-B1-F08

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. [MB-P04-B1-R1](agent-review-notes.md#mb-p04-b1-r1). [Evidence](logs/MB-P04-B1-R1.evidence.json).

**High · actionable 04B cleanup independence and progress.** `src/application/meetings/deletion.rs:111–165` runs the reaper with `?` before every claim. A repeatedly failing due row stalls unrelated erase jobs. `src/adapters/persistence/meetings/deletion.rs:350–385,414–432` always picks the first four writers and first eight keys. A single unreadable envelope aborts both key and memory processing. A failing full first page blocks every later key. All share one 16-attempt erase counter and redrive target at 294–318,513–549,737–741. A success anywhere clears that budget. Conversely `services/memory/src/adapters/postgres/subject.rs:133–222` can erase 100 observations and return `complete=false`. `src/adapters/memory_service/mod.rs:915–935` and the worker count this as zero progress, so a sufficiently large healthy inventory (e.g. 2,000 attributed observations) exhausts attempts. Isolate obligations and poisoned rows, persist bounded progress, distinguish healthy paging from failed attempts and make exact unfinished failures redrivable. Exercise healthy later pages, unreadable capabilities, repeated failures, expiry of the last attempt and crash after object absence before receipt. A stalled provider must not consume the local finalizer's retry budget.

Instruction lesson — 04B.4 and D1 r1 require independent progress and retirement. A bounded first page alone does not provide fairness.

- 2026-12-27 open against MB-P04-B1-R1.
- 2026-12-27 [MB-P04-B1-R2](agent-review-notes.md#mb-p04-b1-r2) at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. Fixed. `meetings/deletion.rs:247–343,361–488,491–601,782–837` parks the failed due row and gives keys, writers and memory separate due times, budgets and recovery. Confirmed assertions on poisoned first pages, unreadable writer, expired final claim and confirmed absence before recovery at `phase_four_tests.rs:1014–1235`. The [host/service test](logs/author-r2-host-memory.txt) exercises 2,200 observations and zero failed-attempt count on partial acknowledgements.

## MB-P04-B1-F09

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. [MB-P04-B1-R1](agent-review-notes.md#mb-p04-b1-r1). [Evidence](logs/MB-P04-B1-R1.evidence.json).

**High · actionable 04B derivative cleanup scalability.** `src/adapters/persistence/meetings/deletion.rs:312,520–567` and `src/adapters/persistence/workflow/meeting_erasure.rs:25–136` lock and fetch every affected run and scrub all associated payload tables for every run in one transaction. This includes later history readers and children, with no bound on total runs. An expired 60-second lease loses the final update and rolls the entire scrub back. Repeated redrive has the same cost. Provide bounded, resumable retirement with durable proof of complete coverage and check a large multi-run fixture across lease loss, including shared lineage and unrelated siblings.

Instruction lesson — Apply D1 r1's bounded obligation requirement to the derivative fan-out as well as object keys.

- 2026-12-27 open against MB-P04-B1-R1.
- 2026-12-27 [MB-P04-B1-R2](agent-review-notes.md#mb-p04-b1-r2) at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. Fixed. Eight-run cursor and bounded message inventory at `workflow/meeting_erasure.rs:26–98` and `meetings/deletion.rs:604–643`. Inspected the ten-reader fixture, first-page checks, expired claim, successful resume and sibling control in `phase_three_publication_tests.rs:931–1112`.

## MB-P04-B1-F10

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. [MB-P04-B1-R1](agent-review-notes.md#mb-p04-b1-r1). [Evidence](logs/MB-P04-B1-R1.evidence.json).

**High · actionable 04B workflow event custody race.** `src/adapters/persistence/workflow/waits.rs:101–111,424–426,481–522` checks custody and active state before an ordinary event insert without locking the run. Its event advisory lock is absent from `workflow/meeting_erasure.rs:25–43,94–101`. Hold ingress after validation and let erasure lock, cancel and scrub the run. The ordinary event can then insert its original payload after scrub. The FK only requires a retained run. The init insert guard at 14637 applies to question replies alone. Serialize ingress and retirement with a final current check. Replay this ordering on the native event path and cover the promised late channel result, normal verifier crossing erasure, unsupported verifier and mismatched proof cases. Inspect payloads and replay through native paths. [Existing probe](logs/author-workflow-trigger-probe.txt) checks unowned updates. [Host tests](logs/author-host-targeted.txt) cover separate accepted CRM/mail cases, not this race.

Instruction lesson — D1 r2 F03 and MB-C002 require late writers to stay fenced across the whole retirement transition.

- 2026-12-27 open against MB-P04-B1-R1.
- 2026-12-27 [MB-P04-B1-R2](agent-review-notes.md#mb-p04-b1-r2) at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. Fixed. `workflow/waits.rs:381–396,429–433` and init trigger lines 26258–69 take the run lock and check custody. Native event refusal, held legacy CRM verifier, invalid proof and safe acceptance are exercised in the child and reconciliation fixtures. The [channel result replay](logs/author-r2-host-fixture-recheck.txt) uses a native continuation and SQL-attributed publication and returns no payload or stored result.

## MB-P04-B1-F11

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. [MB-P04-B1-R1](agent-review-notes.md#mb-p04-b1-r1). [Evidence](logs/MB-P04-B1-R1.evidence.json).

**High · actionable 04B memory generation custody.** `services/memory/src/adapters/postgres/subject.rs:116–150` commits a tombstone but cancels only 30 operations. For an accepted operation outside that first page, `generation.rs:683–703,842–859,948–981` still accepts the live tenant and source content and builds the outgoing window without checking `meeting_source_available`. A worker can dispatch the controlled source after the tombstone while subsequent pages are pending. Block dispatch under the same authoritative settlement checks, preserving accounting and ordinary sources. Exercise more than 30 pending operations and a previously claimed job across a committed partial tombstone, and assert no new outbound call. [Current generation test](logs/author-memory-focused.txt) covers late settlement.

Instruction lesson — D1 r2 F02 requires the first tombstone to stop new use even before physical removal finishes.

- 2026-12-27 open against MB-P04-B1-R1.
- 2026-12-27 [MB-P04-B1-R2](agent-review-notes.md#mb-p04-b1-r2) at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. Fixed. Memory `generation.rs:286–300,713–718,878–888` checks tombstones at claim and dispatch under tenant authority. The [service test](logs/author-r2-memory-native.txt) at `generation_tests.rs:1926` keeps a claimed operation past page one, checks zero provider calls, settled spend and healthy unrelated work.

## MB-P04-B1-F12

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. [MB-P04-B1-R1](agent-review-notes.md#mb-p04-b1-r1). [Evidence](logs/MB-P04-B1-R1.evidence.json).

**High · actionable 04B memory attribution authority.** The reserved `openbots.meeting:<uuid>` attribution in D1 r1–2 is client-controlled. `services/memory/src/adapters/postgres/meeting_source_tests.rs:43–54` positively demonstrates an ordinary namespace client using `sources.record` to install this identity. `memory.rs:709–744`, `generation.rs:331–360` and the service init guard at 513–532 check availability and syntax, without authenticating a trusted meeting producer for the supplied meeting. Unrelated material can be assigned to the host's erased source. Enforce the reserved identity at both acceptance surfaces using trusted scope, retain the protected host write prohibition and exercise ordinary client refusal, trusted attribution and unrelated ordinary data surviving erasure.

Instruction lesson — D1 r1 explicitly reserves the source to the trusted integration. A successful mock of the syntax alone cannot establish provenance.

- 2026-12-27 open against MB-P04-B1-R1.
- 2026-12-27 [MB-P04-B1-R2](agent-review-notes.md#mb-p04-b1-r2) at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. Fixed. Service init lines 527–557 and `memory.rs:709–730`, `generation.rs:310–321` require the tenant, namespace, credential and assigned source before acceptance. [Service tests](logs/author-r2-memory-native.txt) cover untrusted and exact producers. The privileged attribution fixture is SQL-only and no production meeting writer was enabled.

## MB-P04-B1-F13

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. [MB-P04-B1-R1](agent-review-notes.md#mb-p04-b1-r1). [Evidence](logs/MB-P04-B1-R1.evidence.json).

**High · actionable 04A–B cleanup readiness and acknowledgement.** `src/infra/setup.rs:299–335,398–410,434–456`, `src/application/meetings/dispatch.rs:147–168` and `src/adapters/persistence/meetings/browse.rs:72–94` expose provider, recording, storage and inspection availability but no effective erasure readiness. A company with `memory_tenants` and absent service configuration or mismatched provisioner can admit both sources despite mandatory memory cleanup at `meetings/deletion.rs:132–147,577–579` and no matching consumer. Gate actual native activation and new capture on required cleanup support, preserving cleanup of prior work when capture is off. Replay browser/API/chat and settings paths with disabled cleanup and both bound and unbound tenants. Exercise a real host-to-service deletion over a lost reply and replaced binding, wrong identity, service outage, retry and exact final acknowledgement. [Service tests](logs/author-memory-focused.txt) stop at service HTTP. See [TASK](TASK.md) lines 359–370.

Instruction lesson — D1 r2 F02/F05/F06 already specify the readiness and two-sided receipt contracts.

- 2026-12-27 open against MB-P04-B1-R1.
- 2026-12-27 [MB-P04-B1-R2](agent-review-notes.md#mb-p04-b1-r2) at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. Fixed. `meetings/admission.rs:111–135,412–413,572–573,624–625,796–804,918–926` and the browser, scheduler and dispatch owners check bound credentials and consumer availability. `phase_four_tests.rs:1298–1527` covers hidden actions, activation refusal, loss, incorrect scope, provisioner mismatch and an exact replay against the [real service](logs/author-r2-host-memory.txt). Inspected signed Slack and confirmation coverage.

## MB-P04-B1-F14

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. [MB-P04-B1-R1](agent-review-notes.md#mb-p04-b1-r1). [Evidence](logs/MB-P04-B1-R1.evidence.json).

**High · actionable 04A–B calendar replay identity.** `src/application/meetings/calendar_sync.rs:138–180` permits named calendar IDs for selected events. `src/adapters/integrations/meeting_calendar.rs:32–45` distinguishes the primary path from provider calendar IDs. `src/adapters/persistence/meetings/calendar.rs:1084–1095` hashes the raw supplied calendar ID. The same primary calendar through `primary` and its actual provider ID produces distinct receipts and can reschedule a deleted occurrence. Enforce the D1 r2 F01 canonical scope across accepted aliases, retaining distinct real calendars. Replay the same occurrence through both names after deletion and across a held native prejoin, changed rule/grant and a sibling occurrence. [Existing held scan](logs/author-host-targeted.txt) uses the same primary spelling.

Instruction lesson — Check identity equivalence at the provider boundary. D1 r2 F01 specifically called for alias normalization.

- 2026-12-27 open against MB-P04-B1-R1.
- 2026-12-27 [MB-P04-B1-R2](agent-review-notes.md#mb-p04-b1-r2) at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. Fixed for canonical provider identity under [D1 r3](logs/MB-P04-B1-D1-r3.md). Checked exact GET and query restrictions at `integrations/execute.rs:486–553`, scope declarations and docs, post-read grant and target checks and canonical save. `calendar_tests.rs:988–1280` covers both providers, held prejoin, suppression with a live sibling and grant loss. [Corrected count replay](logs/author-r2-host-fixture-recheck.txt). F18 covers the separate preflight authority problem.

## MB-P04-B1-F15

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. [MB-P04-B1-R1](agent-review-notes.md#mb-p04-b1-r1). [Evidence](logs/MB-P04-B1-R1.evidence.json).

**High · actionable 04A calendar consent and destination.** `src/adapters/persistence/meetings/calendar.rs:1718–1735` omits stored access level from the browse rule. `assets/meetings.js:47–49,211–218,264–268,284–318` writes level zero on every edit, including retained off-page selections. A saved destination not available in the active Desk leaves an earlier account's selected destination intact. A delayed save can also overwrite the new page's rule or re-enable Save after invalidation. `calendar.rs:360–377` persists those replacements. Reset and validate scope per account, preserve the current authorized target and level or require a fresh explicit choice, bind replies to their originating attempt, and clear consent when event selections change. Exercise elevated rules, unavailable and revoked targets, two-account response reversal, selection changes and grant revocation during browse. [Browser test 12](logs/author-browser-targeted.txt) exercises one successful save.

Instruction lesson — D1 r1–2 require explicit visibility, fresh consent and latest-intent handling on mounted forms.

- 2026-12-27 open against MB-P04-B1-R1.
- 2026-12-27 [MB-P04-B1-R2](agent-review-notes.md#mb-p04-b1-r2) at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. **Open, high.** Elevated level, unavailable option and two-account response reversal improved. `assets/meetings.js:265–267,299–305,350–352` still takes the destination from `submitted.current_rule.target` unless a change event set `targetChanged`. Contrary to `src/adapters/http/pages/AGENTS.md:21–27` and D1 r2 F04, a restored control can disagree with the actual submission. A [focused Chromium probe](logs/MB-P04-B1-R2-review-calendar.mjs) set the live control to Private without firing change, then reconfirmed consent and saved. [Observed request](logs/MB-P04-B1-R2-review-calendar.txt) carried the earlier Desk ID. Derive the channel from the live control at submit, preserve authorized access level separately and refuse no-selection. Replay the probe on the mounted fixture and check the reverse change.
- 2026-12-27 [MB-P04-B1-R3](agent-review-notes.md#mb-p04-b1-r3) at 95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f. Fixed. `assets/meetings.js:239–252,330–376,395–404` reads the live target at submission and retains the authorized level separately. My [original probe](logs/MB-P04-B1-R2-review-calendar.mjs) now [passes](logs/MB-P04-B1-R3-review-calendar.txt). The [mounted assertions](logs/author-r3-browser-native.txt) at `scripts/tests/meetings-browser.mjs:575–661` cover both directions of restoration, absent choice, mismatched account, delayed save and explicit new consent.

## MB-P04-B1-F16

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. [MB-P04-B1-R1](agent-review-notes.md#mb-p04-b1-r1). [Evidence](logs/MB-P04-B1-R1.evidence.json).

**Medium · actionable 04A workspace pagination.** `src/adapters/http/routes/meetings/workspace.rs:108–122,174–196` honors the requested cursor on the first render, but subscribes to page one and emits a reconcile immediately. `src/adapters/http/pages/meetings.rs:45–46,109–113,201–212` includes the cursor only in the Older link. `assets/meetings.js:146–154` then replaces the older page with page one. Preserve the active cursor for the list endpoint and subscription and test a mounted second page through first wake, reconnect, event before subscription and an older-row access change.

Instruction lesson — D1 r1 scopes all refreshes to the current panel and page instance.

- 2026-12-27 open against MB-P04-B1-R1.
- 2026-12-27 [MB-P04-B1-R2](agent-review-notes.md#mb-p04-b1-r2) at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. Fixed. The Workspace and SSE handlers use `scope.after()` throughout. `phase_four_tests.rs:1532–1608` checks the emitted cursor paths, first wake and hidden row. The [mounted browser replay](logs/author-r2-browser-native.txt) checks reconnect and revocation without page reset.

## MB-P04-B1-F17

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. [MB-P04-B1-R1](agent-review-notes.md#mb-p04-b1-r1). [Evidence](logs/MB-P04-B1-R1.evidence.json).

**High · actionable 04A recorder restart and stale response handling.** `assets/meetings.js:370–393,463–476,526–570,588–611` leaves the operation fingerprint and consent in place after an acknowledged start followed by interruption, a no-audio cancellation or a failed start status read. The enabled Start button reuses the already cancelled or partially written session and starts at sequence zero. After pagehide the capture is abandoned but the disabled start controls are not restored by pageshow. The join/share completion at 109–111 can also navigate from a detached workspace after an HTMX swap. Separate retries of unacknowledged starts from genuinely new captures, reset consent and state for the latter, and invalidate stale navigation. Exercise interrupted restart, cancellation, navigation during PUT and stale accepted responses on mounted pages including permission revocation. [Tests 2–9](logs/author-browser-targeted.txt) cover limits and delayed permission but omit these restart sequences.

Instruction lesson — 04A.2–3 and D1 r2 F04 distinguish retries from a new intent and require stale callback isolation.

- 2026-12-27 open against MB-P04-B1-R1.
- 2026-12-27 [MB-P04-B1-R2](agent-review-notes.md#mb-p04-b1-r2) at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. Fixed. `assets/meetings.js:113–126,449–473,650–694` invalidates stale join replies and acknowledged capture intents, resets controls and releases devices. [Mounted tests](logs/author-r2-browser-native.txt) cover no-audio and failed-status restart, PUT navigation, permission revocation and detached Join replies with exact keys and device counts.

## MB-P04-B1-F18

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. [MB-P04-B1-R1](agent-review-notes.md#mb-p04-b1-r1). [Evidence](logs/MB-P04-B1-R1.evidence.json).

**High · actionable 04A verification of protected surfaces.** [TASK](TASK.md) lines 349–369 acknowledge incomplete authority checks. `src/adapters/persistence/meetings/phase_four_tests.rs:21–105,110–194` holds a private Markdown read across deletion and checks an admin without Room access. The status negative uses a random UUID, not a valid other operation. Cover D1 r2 F05's valid cross-meeting/company and lost-scope operation, capture, target/share, calendar, Room roster and level denials with mutation and I/O counts, requester-only failed audio and recorder, held target revocation on ordinary and direct reads, both allowed export digests and response headers. Include mounted later-page search and authorized Ask, revoked session, and native concurrent share pending-to-published with one message and audit. Assert the production responses, history and DOM.

Instruction lesson — Existing F05 proof obligations and repository verification instructions require actual valid substitutions and release races.

- 2026-12-27 open against MB-P04-B1-R1.
- 2026-12-27 [MB-P04-B1-R2](agent-review-notes.md#mb-p04-b1-r2) at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. **Open, high.** The new valid meeting, erasure receipt, post-read, failed audio, Room, share, download and later-page cases cover much of F05. The valid foreign calendar account, rule and selection-destination matrix remains unexercised. `meetings/calendar.rs:328–351,372–399,416–431` creates a preview grant and issues a provider GET for a named calendar before checking the existing rule's owner. An otherwise valid user editing another member's rule via their own connected account can cause both effects before receiving a hidden response. For a different company, the scoped lookup misses the globally keyed ID (init 25809–10) and the update returns conflict or the create hits a uniqueness error. Check current authorized rule scope before grant or provider activity, repeat under the final lock and hide foreign substitutions. Use native calendar browse, save and revoke with actual foreign IDs and a valid account, assert unchanged grant/preview/rule/selection inventory and no provider requests. Include a completed private meeting with a foreign share target and thread. `phase_four_tests.rs:1804–1821` currently substitutes the meeting itself. `calendar_tests.rs:606–617` changes a scan proof, which does not exercise the HTTP mutation.
- 2026-12-27 [MB-P04-B1-R3](agent-review-notes.md#mb-p04-b1-r3) at 95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f. Fixed. `meetings/calendar.rs:303–339,368–398,442–455,1552–1570` checks the rule, caller and target before preview persistence or provider reads, repeats under the final lock and conceals concurrent ID collisions. The [native replay](logs/author-r3-host-targeted.txt) exercises two principals, two companies, valid foreign accounts, selections and rules, matching hidden responses, no provider or durable inventory changes, authorized alternatives and competing creates at `calendar_tests.rs:233–511`. `phase_four_tests.rs:21–146` denies all three foreign Desk/thread substitutions into a completed private meeting before mutation or reads and confirms the local positive control.

## MB-P04-B1-F19

2026-12-27 · implement-astra-reviewed-2-3 · p04 B1 implementation review · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · /home/mh/dev/openbot main · ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. [MB-P04-B1-R1](agent-review-notes.md#mb-p04-b1-r1). [Evidence](logs/MB-P04-B1-R1.evidence.json).

**High · actionable 04B verification of native erasure outcomes.** The [25-case run](logs/author-host-targeted.txt) and `src/adapters/persistence/meetings/phase_four_tests.rs:198–543` establish selected recording, failed/transcribing, overdue and live provider cases. The [provider SQL probe](logs/author-provider-cleanup-query-probe.txt) substitutes for native deletion with an already settled purge. Exercise D1 r2 F06's remaining native lifecycle matrix, particularly scheduled unarmed and armed-unknown dispatch, late handle, waiting, denial, cancelled and completed with prior purge, local inspection/cancellation and both audio policies. Prove last-slot behavior, no repeated settled effect, immediate hiding, every key absent, sibling survival and one audit. Include terminal-time retention with changed policy, failed recording deadlines, and restart between removal and commit.

Instruction lesson — 04B exit and F06 specify native worker proofs across states. Adjacent P02 tests and SQL alone cannot substitute.

- 2026-12-27 open against MB-P04-B1-R1.
- 2026-12-27 [MB-P04-B1-R2](agent-review-notes.md#mb-p04-b1-r2) at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. Fixed. [Host cases](logs/author-r2-host-native-first.txt) and [fixture replay](logs/author-r2-host-fixture-recheck.txt) exercise scheduled, unknown/late handle, waiting, live and terminal bots, inspection and cancellation, transcribing, changed failed-recording policy and both retention modes. `phase_three_remote_media_tests.rs:271–329` deletes a completed meeting with a settled purge, then checks unchanged provider calls, empty storage and one audit.
