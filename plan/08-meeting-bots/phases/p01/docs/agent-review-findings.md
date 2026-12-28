# MB-P01 independent findings

## MB-P01-B1-F01

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 architecture · [MB-P01-B1-AR1](agent-review-notes.md#mb-p01-b1-ar1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · [MB-P01-B1-D1 r1](logs/MB-P01-B1-D1-r1.md) lines 7–11, 43–46.

**High · actionable architecture and recovery gap.** The planned tenant FKs, credential custody and purge ledger cover disabling or switching providers. They leave the parent deletion contract undecided. Both src/adapters/persistence/company.rs:113–147 and user_lifecycle.rs:87–128 delete companies after retiring other resources. The latter also deletes users with memberships elsewhere. Cascading through those paths with an unresolved provider create or pending object write could destroy its only cleanup record or credential. Unconditional RESTRICT can also break established teardown. README D5, card 04B lines 112–126 and src/adapters/persistence/AGENTS.md:106–110 require survival of obligations. Record the 01A ownership and FK contract for these paths and its discriminating database proof. Include how final deletion can scrub required remote URL ciphertext under 01A's checks. Full orchestration and races can remain in 04B with an explicit handoff. This is a gate omission, no code defect asserted.

Instruction lesson — the existing caller and parent lifecycle instructions directly cover this case. No new rule proposed.

- 2026-12-26 open against r1.
- 2026-12-26 fixed at architecture level in [D1 r2](logs/MB-P01-B1-D1-r2.md), rechecked in [MB-P01-B1-AR2](agent-review-notes.md#mb-p01-b1-ar2). Lines 6–7 define the pre-cascade blocker, non-cascading live actor references, preserved custody, drained tombstone and explicit verification through both parent removal paths. The lock order agrees with user_lifecycle.rs:31–83. Full drain orchestration remains in 04B.

## MB-P01-B1-F02

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 architecture · [MB-P01-B1-AR1](agent-review-notes.md#mb-p01-b1-ar1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · [MB-P01-B1-D1 r1](logs/MB-P01-B1-D1-r1.md) lines 7, 15, 17, 27–48.

**Medium · actionable authorization and verification gap.** README D4 lines 137–146 explicitly assigns restricted append-only audit to 01A and requires testing policy denial and lookup errors through composition. The proposed transactional audit does not specify who can write, how mutation is prevented or how logical uniqueness is tested. The acceptance rows do not exercise denial/error at all. The current policy at src/application/workflow/trigger_admission.rs:223–236 always allows, so happy-path worker tests cannot distinguish a missing check. Pin the audit owner and invariant, and map tests for unauthorized mutation, replay counts and rollback. Map denial/error through actual 01B wiring including readiness enqueue and before an external call, plus permitted cleanup. Identify later-card policy and audit proofs at handoff.

Instruction lesson — original D4 and verification-contracts.md already cover this. No new rule proposed.

- 2026-12-26 open against r1.
- 2026-12-26 fixed at architecture level in [D1 r2](logs/MB-P01-B1-D1-r2.md), rechecked in [MB-P01-B1-AR2](agent-review-notes.md#mb-p01-b1-ar2). Lines 8–9 define transition-trigger ownership, guarded audit rows, logical uniqueness, atomic rollback and policy denial/error checks through real composition, including the permitted cleanup case.

## MB-P01-B1-F03

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 architecture · [MB-P01-B1-AR1](agent-review-notes.md#mb-p01-b1-ar1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · [MB-P01-B1-D1 r1](logs/MB-P01-B1-D1-r1.md) line 45.

**Low · actionable contract inventory gap.** src/adapters/http/routes/ui_knowledge_view_tests.rs:259 implements the fully qualified FileStorage trait for RevokeDuringStorageRead. The three listed implementations omit this fourth required consumer. Add its disposition to the impact mapping and cover its explicit method in the all-target check. A default success for deletion would contradict src/application/AGENTS.md:12–15.

Instruction lesson — using a search that includes qualified trait names helped identify this consumer. Existing exhaustive search guidance suffices.

- 2026-12-26 open against r1.
- 2026-12-26 fixed at architecture level in [D1 r2](logs/MB-P01-B1-D1-r2.md), rechecked in [MB-P01-B1-AR2](agent-review-notes.md#mb-p01-b1-ar2). Line 10 adds the missing implementation and targeted check. ui_knowledge_view_tests.rs:251–256,315–320 currently supplies no wrapped storage field. Delegation would require wiring one into the fixture. The gated obligation is an explicit method with unchanged read-time revocation. Check all targets and the named demotion regression at implementation review.

## MB-P01-B1-F04

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 implementation · [MB-P01-B1-R1](agent-review-notes.md#mb-p01-b1-r1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot main · e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418 · 82647087583e9f90036a84edbcf5f1e6eddbe1a0a8f2dcad7f8f9bb1be013cd1.

**High · actionable custody invariants defect.** The init migration at lines 25634–25659 accepts one matching chunk and only checks the other chunks' declared states. Completion counts JSON and Markdown, ignoring both the manifest generation and optional audio evidence. On fresh PostgreSQL the [probe](logs/MB-P01-B1-R1-B-probe.sql) [accepted](logs/MB-P01-B1-R1-B-probe.txt) a two-chunk recording with only one linked attempt, then Completed at generation 1 with a generation 2 manifest and reserved retained audio. This breaks 01A's sealed recording, all-verified manifest and D5 custody requirements. Check every linked entry and the winning generation. Add discriminating SQL refusal cases and positive controls. The current persistence/meetings/tests.rs:849–875 negative case has no chunk row at all.

Instruction lesson — the existing plan, repository and verification guidance already calls for this check. No instruction revision proposed.

- 2026-12-26 open against R1.
- 2026-12-27 fixed at [MB-P01-B1-R2](agent-review-notes.md#mb-p01-b1-r2), digest 2de96a9215a1310b33b942a4227e878eda6cecc79acf0411f34c54c2d1426a6d. Init lines 25634–25665 now validate every chunk linkage, contiguous key, declared evidence, manifest generation and entry. Independently [replayed](logs/MB-P01-B1-R2-B-sql.txt) the old invalid transition and matching positive and negative controls.

## MB-P01-B1-F05

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 implementation · [MB-P01-B1-R1](agent-review-notes.md#mb-p01-b1-r1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot main · e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418 · 82647087583e9f90036a84edbcf5f1e6eddbe1a0a8f2dcad7f8f9bb1be013cd1.

**High · actionable concurrency and lifecycle defect.** src/adapters/persistence/meetings/jobs.rs:98–105 skips a poll queued before Transcribing only at work start. finish at 146–177 rechecks generation but permits a now-obsolete poll to run completion at 280–305. A signed Ready while the status call is in flight changes the session to Transcribing with retrieval queued. A delayed poll authentication error or 404 then runs stop_capture, moving the session to Failed and scheduling upstream purge before artifact commit (365–375, transitions.rs:225–244). Likewise a stale Denied or Failed observation ignored at transitions.rs:259–264 can still mark the only fallback poll done at jobs.rs:344–351. Enforce D3 expected-state fencing and let only accepted outcomes finish polling. Test both commit orders with two connections, a blocked poll, a real signed callback and assertions on final state, work and forbidden cleanup.

Instruction lesson — the existing plan, repository and verification guidance already calls for this check. No instruction revision proposed.

- 2026-12-26 open against R1.
- 2026-12-27 fixed at [MB-P01-B1-R2](agent-review-notes.md#mb-p01-b1-r2), digest 2de96a9215a1310b33b942a4227e878eda6cecc79acf0411f34c54c2d1426a6d. Poll completion compares the captured provider state and checks for superseding progress. Observations must actually advance the session to terminate normal polling. Both race orders passed in [leases tests](logs/MB-P01-B1-R2-B-targeted.txt).

## MB-P01-B1-F06

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 implementation · [MB-P01-B1-R1](agent-review-notes.md#mb-p01-b1-r1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot main · e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418 · 82647087583e9f90036a84edbcf5f1e6eddbe1a0a8f2dcad7f8f9bb1be013cd1.

**High · actionable lease loss and recovery defect.** src/application/meetings/webhook.rs:194–234 runs provider work under a 35-second timeout after credential loading and policy checks. No concurrent ownership or generation check cancels the real future on lost lease. jobs.rs:82–143 commits the ownership check before credential I/O. There is only a final settlement fence. tests.rs:1040–1089 explicitly shuts down and waits before simulating expiry, so it cannot detect continued work after a takeover. D3 requires cancellation on loss. Prove takeover during a blocked provider call, same-owner fresh execution, drop of the old future and zero stale effects. Also cover lease loss during pre-call waits.

Instruction lesson — the existing plan, repository and verification guidance already calls for this check. No instruction revision proposed.

- 2026-12-26 open against R1.
- 2026-12-27 fixed at [MB-P01-B1-R2](agent-review-notes.md#mb-p01-b1-r2), digest 2de96a9215a1310b33b942a4227e878eda6cecc79acf0411f34c54c2d1426a6d. Worker monitors ownership concurrently and rechecks just before I/O. [Both takeover cases](logs/MB-P01-B1-R2-B-targeted.txt) dropped the blocked future, including policy wait, and only the new execution advanced.

## MB-P01-B1-F07

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 implementation · [MB-P01-B1-R1](agent-review-notes.md#mb-p01-b1-r1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot main · e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418 · 82647087583e9f90036a84edbcf5f1e6eddbe1a0a8f2dcad7f8f9bb1be013cd1.

**High · actionable provider cleanup evidence defect.** src/adapters/meetings/recall.rs:199–212 propagates NotFound on a leave command even after GET identified an active bot. persistence/meetings/jobs.rs:288–294 then treats any NotFound with a known handle as confirmed exit, releases quota and settles leave, permitting purge. A command endpoint 404 alone does not establish handle absence. recall.rs:245–256 also accepts any 2xx with matching id for purge, including a pending 202. The [documented Recall deletion success](https://docs.recall.ai/reference/bot_delete_media_create) is 200. Preserve uncertainty and recheck ambiguous outcomes through the scoped status contract. Verify active bot followed by leave 404 and unresolved purge response using a scripted peer through the worker. Neither may settle prematurely.

Instruction lesson — the existing plan, repository and verification guidance already calls for this check. No instruction revision proposed.

- 2026-12-26 open against R1.
- 2026-12-27 fixed at [MB-P01-B1-R2](agent-review-notes.md#mb-p01-b1-r2), digest 2de96a9215a1310b33b942a4227e878eda6cecc79acf0411f34c54c2d1426a6d. Recall leave 404 and purge 202 trigger separate scoped lookups, with unconfirmed work pending. [Scripted worker case](logs/MB-P01-B1-R2-B-targeted.txt) kept quota through active leave and deferred purge.

## MB-P01-B1-F08

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 implementation · [MB-P01-B1-R1](agent-review-notes.md#mb-p01-b1-r1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot main · e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418 · 82647087583e9f90036a84edbcf5f1e6eddbe1a0a8f2dcad7f8f9bb1be013cd1.

**High · actionable bounded retries and fairness defect.** src/adapters/persistence/meetings/jobs.rs:315–325 checks binding only after lookup, and bind_handle at transitions.rs:182–199 propagates unique violations. A second request resolving to an already bound account handle rolls back, leaving the poll leased. Claim at jobs.rs:46–65 reclaims it forever. Poll is explicitly outside the 16-attempt guard at 93 and the deadline is checked after binding. Similar errors in receipt processing return through step's question mark before any provider job (application/meetings/webhook.rs:163–178). No poison-batch case from D3 or the accepted mapping was run. Quarantine inconsistent results, bound attempts including repeated abnormal failures and expiry, retain unresolved obligations, and demonstrate a full bad batch cannot starve the next eligible row or leave/purge.

Instruction lesson — the existing plan, repository and verification guidance already calls for this check. No instruction revision proposed.

- 2026-12-26 open against R1.
- 2026-12-27 fixed at [MB-P01-B1-R2](agent-review-notes.md#mb-p01-b1-r2), digest 2de96a9215a1310b33b942a4227e878eda6cecc79acf0411f34c54c2d1426a6d. Duplicate binding is isolated by a savepoint. Reclaimed polls and receipts have bounded attempts and provider claims still run on receipt failure. [Poison and exhaustion cases](logs/MB-P01-B1-R2-B-targeted.txt) passed.

## MB-P01-B1-F09

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 implementation · [MB-P01-B1-R1](agent-review-notes.md#mb-p01-b1-r1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot main · e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418 · 82647087583e9f90036a84edbcf5f1e6eddbe1a0a8f2dcad7f8f9bb1be013cd1.

**Medium · actionable policy composition and credential scope evidence defect.** The signed test helper at src/adapters/persistence/meetings/tests.rs:172–193 constructs a fresh router state per request. Both tenant secrets use the same bytes at 82–85 and 976. The foreign-handle case proves binding only. The policy test at 670–711 manually builds the worker with ProviderSpy and starts in error mode, then switches to deny after enqueue. It does not go through setup.rs:257–290, setup/workers.rs:48–57 and a scripted endpoint as promised by D1 r2 line 9. Wire deny and error into the production composition path, including an allow-to-deny/error change before dispatching an effect, zero observed HTTP calls and permitted known cleanup. Exercise distinct secrets with a valid sibling signature sent to the wrong slug. Include fresh, expired and oversized raw callbacks through shared state.

Instruction lesson — the existing plan, repository and verification guidance already calls for this check. No instruction revision proposed.

- 2026-12-26 open against R1.
- 2026-12-27 fixed at [MB-P01-B1-R2](agent-review-notes.md#mb-p01-b1-r2), digest 2de96a9215a1310b33b942a4227e878eda6cecc79acf0411f34c54c2d1426a6d. Production composition helpers accept injected providers and policy. [Worker replay](logs/MB-P01-B1-R2-B-targeted.txt) observed no denied requests except permitted cleanup. [Signed route cases](logs/MB-P01-B1-R2-targeted-final.txt) separate sibling secrets and check freshness and size.

## MB-P01-B1-F10

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 implementation · [MB-P01-B1-R1](agent-review-notes.md#mb-p01-b1-r1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot main · e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418 · 82647087583e9f90036a84edbcf5f1e6eddbe1a0a8f2dcad7f8f9bb1be013cd1.

**Medium · actionable in-person verification defect.** The STT helper at src/adapters/meetings/tests.rs:347–355 forces a test-only profile on a fixture-model. Tests at 358–493 check the multipart size of a tiny input and refusal of max+1, and inspect formatted errors only. They do not prove the configured model selects the intended wire mode, exact maximum file succeeds under the serialized cap, or that captured logging excludes the key and body as explicitly required by 01C. Exercise the real config-to-profile selection, boundary-sized request, exact model/filename/MIME and captured diagnostics for success and failure. Distinguish the startup helper test from actual AppConfig loading in the mapping.

Instruction lesson — the existing plan, repository and verification guidance already calls for this check. No instruction revision proposed.

- 2026-12-26 open against R1.
- 2026-12-27 fixed at [MB-P01-B1-R2](agent-review-notes.md#mb-p01-b1-r2), digest 2de96a9215a1310b33b942a4227e878eda6cecc79acf0411f34c54c2d1426a6d. Inspected startup child test and startup-profile-to-request paths in adapters/meetings/tests.rs:354–620. [Passing tests](logs/MB-P01-B1-R2-targeted-final.txt) exercise maximum multipart size, actual model selection, headers and tracing canaries on success and failure.

## MB-P01-B1-F11

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 implementation · [MB-P01-B1-R1](agent-review-notes.md#mb-p01-b1-r1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot main · e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418 · 82647087583e9f90036a84edbcf5f1e6eddbe1a0a8f2dcad7f8f9bb1be013cd1.

**Medium · actionable dispatch job contract defect.** Card 02A enqueues a leased dispatch before the worker enters Dispatching. src/adapters/persistence/meetings/transitions.rs:63–86 unconditionally inserts another dispatch outcome_unknown job under the same company/session/action/generation. The unique constraint at migration:25538 rejects the worker's transition when the queued job exists. tests.rs:128–150 begins directly on an empty queue. bind_handle at 196–199 clears any leased dispatch with no execution or generation predicate. Make the 01B handoff usable by a prequeued claimant, preserving the stable request and ownership guards while permitting only the specified cleanup path for stale successes. Test a real prequeued, claimed row, competing takeover, lost acknowledgment and one durable dispatch identity.

Instruction lesson — the existing plan, repository and verification guidance already calls for this check. No instruction revision proposed.

- 2026-12-26 open against R1.
- 2026-12-27 fixed at [MB-P01-B1-R2](agent-review-notes.md#mb-p01-b1-r2), digest 2de96a9215a1310b33b942a4227e878eda6cecc79acf0411f34c54c2d1426a6d. An existing leased dispatch transitions once into durable polling. Reconciliation can settle only the original unknown or expired operation. [Prequeued case](logs/MB-P01-B1-R2-B-targeted.txt) confirms same-owner takeover, stale refusal and one dispatch row.

## MB-P01-B1-F12

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 implementation · [MB-P01-B1-R1](agent-review-notes.md#mb-p01-b1-r1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot main · e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418 · 82647087583e9f90036a84edbcf5f1e6eddbe1a0a8f2dcad7f8f9bb1be013cd1.

**Medium · actionable SQL verification defect.** src/AGENTS.md:205–218 and src/adapters/persistence/AGENTS.md:282–302 require cargo sqlx prepare -- --all-targets after SQL changes even for dynamic queries. No such result appears in TASK or the R1 evidence. The literal PREPARE inventory and offline check exercise different contracts. Regenerate on a disposable migrated fixture and record the cache diff and command result, or explicitly record inability to run the check.

Instruction lesson — the existing plan, repository and verification guidance already calls for this check. No instruction revision proposed.

- 2026-12-26 open against R1.
- 2026-12-27 fixed at [MB-P01-B1-R2](agent-review-notes.md#mb-p01-b1-r2), digest 2de96a9215a1310b33b942a4227e878eda6cecc79acf0411f34c54c2d1426a6d. Inspected [SQLx preparation](logs/MB-P01-B1-R2-sqlx.txt) and [offline all-target check](logs/MB-P01-B1-R2-all-targets.txt). Fresh migration accepted, no cache changes.

## MB-P01-B1-F13

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 implementation · [MB-P01-B1-R1](agent-review-notes.md#mb-p01-b1-r1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot main · e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418 · 82647087583e9f90036a84edbcf5f1e6eddbe1a0a8f2dcad7f8f9bb1be013cd1.

**Medium · actionable capture deadlines defect.** src/adapters/persistence/meetings/jobs.rs:174,353–362 applies leases.rs:37–43 exponential backoff to every successful ordinary poll. After several successful observations the next poll can be 128–134 seconds out even for an ended call or a deadline a second away. transitions.rs:296–308 uses greatest, so a waiting/joined notification cannot tighten an already late poll. The expired path at jobs.rs:336–343 cancels active capture and the one at 353–359 fails and purges an ended call whose transcript is still processing. A normal call lasting to the duration cap can thus lose its transcript. Enforce the capture deadline independently of transient retry backoff and distinguish stopping attendance from bounded post-exit transcript readiness. Test a long active call near cap and a final transcript arriving after confirmed exit.

Instruction lesson — the existing plan, repository and verification guidance already calls for this check. No instruction revision proposed.

- 2026-12-26 open against R1.
- 2026-12-27 fixed at [MB-P01-B1-R2](agent-review-notes.md#mb-p01-b1-r2), digest 2de96a9215a1310b33b942a4227e878eda6cecc79acf0411f34c54c2d1426a6d. Fixed cadence and deadline clamping stage leave at cap with a separate readiness budget after exit. [Duration case](logs/MB-P01-B1-R2-B-targeted.txt) confirmed no premature purge and one retrieval.

## MB-P01-B1-F14

2026-12-26 · implement-astra-reviewed-2-3 · p01 B1 implementation · [MB-P01-B1-R1](agent-review-notes.md#mb-p01-b1-r1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot main · e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418 · 82647087583e9f90036a84edbcf5f1e6eddbe1a0a8f2dcad7f8f9bb1be013cd1.

**Medium · actionable webhook capacity isolation defect.** D1 r1 line 17 specifies per-account rate and concurrency bounds. src/adapters/http/routes/webhooks/meetings.rs:31–35,51–79,102–130 has a global 32-permit semaphore and 240-per-minute counter per account. A single account can hold all 32 while bodies arrive, rejecting every other tenant. There is no per-account concurrency limit. Add and exercise the missing bound with simultaneous slow and normal requests against one shared production route state, checking another tenant still makes progress and permits release on timeout.

Instruction lesson — the existing plan, repository and verification guidance already calls for this check. No instruction revision proposed.

- 2026-12-26 open against R1.
- 2026-12-27 fixed at [MB-P01-B1-R2](agent-review-notes.md#mb-p01-b1-r2), digest 2de96a9215a1310b33b942a4227e878eda6cecc79acf0411f34c54c2d1426a6d. Shared per-account semaphore now spans body read until completion or timeout. [Slow body test](logs/MB-P01-B1-R2-targeted-final.txt) held four slots, showed sibling progress and then reacquired the timed-out permits.
