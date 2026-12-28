# MB-P05 independent review findings

## MB-P05-B1-F01

2026-12-27 · implement-astra-reviewed-2-3 · p05 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P05-B1-D1 r1](logs/MB-P05-B1-D1-r1.md) · /home/mh/dev/openbot main · 95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f. [MB-P05-B1-AR1](agent-review-notes.md#mb-p05-b1-ar1).

**High · actionable 05B retry metric contract.** D1 r1 lines 19–26 promise accumulated retries across unsettled jobs. That inventory does not identify retries. In src/adapters/persistence/meetings/jobs.rs lines 62, 255–266, 335–338, 381–392, 480–507, normal successful tracking polls and actual retries both increment attempts and can return pending with the same stored state. Subtracting the initial claim still counts successful periodic work. Conversely deletion.rs lines 77–87, 382–383, 455–456, 497–501 and 579–584 show an erase job can have zero attempts and be pending while memory or object retries have exhausted their independent limits and require redrive. This risks false retry alerts on healthy meetings and zero retries on blocked cleanup. Define an observable retry scope and distinguish retries from normal claims, preserving visibility of failed cleanup per 04B and README D3. Map decisive checks for repeated healthy poll, actual retry and independent object or memory exhaustion with recovery. Keep the operator guide faithful to what the signal measures.

Instruction lesson — For operational metrics trace the counter writers and resets, including healthy progress and independent retry budgets.

- 2026-12-27 open against MB-P05-B1-D1 r1.
- 2026-12-27 fixed at decision level in [D1 r2](logs/MB-P05-B1-D1-r2.md), [MB-P05-B1-AR2](agent-review-notes.md#mb-p05-b1-ar2), unchanged accepted P04 snapshot. The pending marked provider retries exclude healthy tracking polls. Exhausted storage and memory obligations follow their separate due and redrive predicates. Worker and erasure checks remain due.

## MB-P05-B1-F02

2026-12-27 · implement-astra-reviewed-2-3 · p05 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P05-B1-D1 r1](logs/MB-P05-B1-D1-r1.md) · /home/mh/dev/openbot main · 95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f. [MB-P05-B1-AR1](agent-review-notes.md#mb-p05-b1-ar1).

**Medium · actionable 05B verification of sampler failure and shutdown.** D1 r1 lines 8–17 and 31–41 commit to bounded failure reporting, retained gauges and cancellation. The mapping only holds and cancels an active sample. That bypasses the normal database failure branch and misses shutdown between iterations required by src/infra/AGENTS.md lines 28–34. Include the production sampler observing a prior successful nonzero snapshot, a failed or timed out sample with bounded redacted failure, no gauge reset and later successful refresh. Cover idle cancellation and active cancellation with supervised joins and no further samples after exit.

Instruction lesson — For polling loops distinguish a failed operation, cancellation during that operation and cancellation between polls in the verification plan.

- 2026-12-27 open against MB-P05-B1-D1 r1.
- 2026-12-27 fixed at decision level in [D1 r2](logs/MB-P05-B1-D1-r2.md), [MB-P05-B1-AR2](agent-review-notes.md#mb-p05-b1-ar2), unchanged accepted P04 snapshot. The real blocked-query timeout, recovery and idle and active stop cases cover the missing branches. Runtime evidence remains due.

## MB-P05-B1-F03

2026-12-27 · implement-astra-reviewed-2-3 · p05 B1 implementation and final integration · B /root/reviewer (gpt-6.3-astra/high selected, worker runtime metadata unavailable) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [D1 r1](logs/MB-P05-B1-D1-r1.md) and [r2](logs/MB-P05-B1-D1-r2.md) · /home/mh/dev/openbot main · [4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496](logs/MB-P05-B1-R1.snapshot.txt). [MB-P05-B1-R1](agent-review-notes.md#mb-p05-b1-r1) · [Evidence](logs/MB-P05-B1-R1.evidence.json).

**High · actionable 05B recovery for exhausted cleanup outside erasure.** README D3 requires visible, redrivable cleanup failures. 05B asks how to retry a failed purge. A completed meeting whose transcript must be retained has no erasure operation. meetings/media.rs lines 484–501 queues purge_provider or purge_objects at completion. jobs.rs lines 49–63, 259–267 and 451–455 stop claiming a failed provider cleanup, as does recording.rs lines 920–939 and 982–990 for failed chunk removal. The only documented command at docs/deploy.md lines 1132–1143 goes through src/main.rs lines 80–89 to deletion.rs lines 782–817, requiring an unfinished erasure receipt and restricting job actions. The selected phase_four_tests.rs lines 605–690 requests DELETE first. This leaves an exhausted remote purge or chunk cleanup stranded until the meeting itself is erased. Provide and document a scoped operator recovery path for failed cleanup on a retained meeting, preserving the original custody and operation identity. Prove a transient outage through exhaustion and exact redrive with intact transcript, no new capture or publication, rejection of wrong scopes and no repeats of settled obligations. Account for equivalent failed cleanup actions.

Instruction lesson — Inventory recovery before and after the deletion fence independently. An erasure-specific operator test cannot prove normal post-commit redrive.

- 2026-12-27 open on MB-P05-B1-R1.
- 2026-12-27 [MB-P05-B1-R2](agent-review-notes.md#mb-p05-b1-r2) · [fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6](logs/MB-P05-B1-R2.evidence.json). **Still open · medium verification gap only.** src/main.rs lines 95–106, 201–209 and meetings/operations.rs lines 31–74 provide the scoped operator command. Verified provider, departure, recording, export and writer eligibility, exhausted retries, wrong scopes, CLI dispatch, preserved transcript, effects and replay in phase_five_cleanup_tests.rs lines 44–243, 382–431 and the mapped recording and media cases. The original missing capability is fixed. [D1 r3](logs/MB-P05-B1-D1-r3.md) lines 32–39 and 47–50 require lock-based controls for competing operators and the deletion handoff. Lines 117–123 use join without establishing overlap. Lines 313–353 hold the contenders for native POST /cancel, which exercises a distinct ownership transfer. No selected test calls the new reset against DELETE or even rejects it on an already fenced meeting. Deletion in deletion.rs lines 126–198 cancels local jobs and retains actual provider custody for the receipt. Hold the original failed remote purge and prove actual contention with an authorized DELETE in both orders. Assert a losing retained reset refuses, a winning one preserves the scheduled obligation, the receipt is authoritative after the fence, and polling settles the original handle exactly once. Establish the two-operator overlap with the same independent barrier. No further design change indicated.
- 2026-12-27 [MB-P05-B1-R3](agent-review-notes.md#mb-p05-b1-r3) · [a6b7366c96edcf70d2cea1ec0a5bdd2fdf2bef66b1b5b1114f4a506c5a82f380](logs/MB-P05-B1-R3.evidence.json). **Fixed.** managed_desk_test_support.rs lines 35–44, 53–71 and 81–106 uses an independent meeting_jobs barrier and the exact database blocking chain. meetings/phase_five_cleanup_tests.rs lines 118–165 proves operator overlap with one successful departure reset. Lines 170–321 exercise both orders of native DELETE and retained provider purge recovery. The original job and handle survive the generation advance. Only the exact receipt can reset a failed purge after deletion. Pending and settled reset attempts refuse. The restarted worker performs one successful original purge after the outage and the receipt replays with one deletion event and a surviving sibling. [Independent targeted replay](logs/MB-P05-B1-R3-review-replay.txt) passed all three cases.

## MB-P05-B1-F04

2026-12-27 · implement-astra-reviewed-2-3 · p05 B1 implementation and final integration · B /root/reviewer (gpt-6.3-astra/high selected, worker runtime metadata unavailable) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [D1 r1](logs/MB-P05-B1-D1-r1.md) and [r2](logs/MB-P05-B1-D1-r2.md) · /home/mh/dev/openbot main · [4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496](logs/MB-P05-B1-R1.snapshot.txt). [MB-P05-B1-R1](agent-review-notes.md#mb-p05-b1-r1) · [Evidence](logs/MB-P05-B1-R1.evidence.json).

**Medium · actionable 05B fresh setup verification.** In meetings/phase_five_operations_tests.rs lines 318–364 and 388–424 the setup fixture starts from AppConfig::for_test, populates STT directly, and installs Recall credentials even for the only recording-only case, asserting their presence. A deployment that accidentally made microphone recording depend on bot credentials would still pass. The environment smoke in src/adapters/meetings/tests.rs lines 435–476 selects a different STT model only. No integrated startup proof exercises the documented self-hosted worker URL or audio-inspection key. Check the published instructions from fresh configuration through the actual environment parser and production readiness seam. Include recording-only without any provider account, remote refusal in that case, and positive and unavailable self-hosted and inspection capability controls with scripted peers. Keep the existing secret and missing storage checks.

Instruction lesson — Treat each advertised mode as its own minimum configuration and assert the absence of unnecessary dependencies.

- 2026-12-27 open on MB-P05-B1-R1.
- 2026-12-27 [MB-P05-B1-R2](agent-review-notes.md#mb-p05-b1-r2) · [fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6](logs/MB-P05-B1-R2.evidence.json). **Fixed.** phase_five_operations_tests.rs lines 468–670 uses fresh processes with isolated environments, actual configuration and setup, default and partial modes, validated worker dispatch and both inspection outcomes. The test peers are introduced after profile validation.

## MB-P05-B1-F05

2026-12-27 · implement-astra-reviewed-2-3 · p05 B1 implementation and final integration · B /root/reviewer (gpt-6.3-astra/high selected, worker runtime metadata unavailable) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [D1 r1](logs/MB-P05-B1-D1-r1.md) and [r2](logs/MB-P05-B1-D1-r2.md) · /home/mh/dev/openbot main · [4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496](logs/MB-P05-B1-R1.snapshot.txt). [MB-P05-B1-R1](agent-review-notes.md#mb-p05-b1-r1) · [Evidence](logs/MB-P05-B1-R1.evidence.json).

**Medium · actionable 05B complete supervised shutdown.** Production src/infra/setup.rs lines 292–301 installs a publication worker after compose_meeting_runtime returns publication None at line 495. src/infra/setup/workers.rs lines 98–104 adds its handle only when present. meetings/phase_five_operations_tests.rs lines 458–486 uses MeetingHttp::build from phase_two_tests.rs lines 79–105 and asserts eight handles. That fixture omits publication. Separate publication tests manually call step, so an unjoined or uncancellable production publisher would pass. Exercise the fully composed supervisor including the actual publisher, verify the expected handles by name and join all on shutdown. Show unfinished publication can resume via polling after cancellation without a duplicate message or run, alongside the existing armed-dispatch case.

Instruction lesson — Check expected worker identities against final production composition, including the services installed after the common builder returns.

- 2026-12-27 open on MB-P05-B1-R1.
- 2026-12-27 [MB-P05-B1-R2](agent-review-notes.md#mb-p05-b1-r2) · [fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6](logs/MB-P05-B1-R2.evidence.json). **Fixed.** phase_three_publication_recovery_tests.rs lines 155–290 drives the startup-installed publisher and actual supervisor stop, joins all nine identities and recovers the committed message through lease expiry and renewed polling. One binding and run survive.

## MB-P05-B1-F06

2026-12-27 · implement-astra-reviewed-2-3 · p05 B1 implementation and final integration · B /root/reviewer (gpt-6.3-astra/high selected, worker runtime metadata unavailable) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [D1 r1](logs/MB-P05-B1-D1-r1.md) and [r2](logs/MB-P05-B1-D1-r2.md) · /home/mh/dev/openbot main · [4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496](logs/MB-P05-B1-R1.snapshot.txt). [MB-P05-B1-R1](agent-review-notes.md#mb-p05-b1-r1) · [Evidence](logs/MB-P05-B1-R1.evidence.json).

**Medium · actionable 05A manual chat journey.** The manual row explicitly requires a pasted URL through the production entry point. meetings/phase_five_operations_tests.rs lines 662–696 only invokes join_command(link) and directly constructs JoinCommand for admission. Nothing posts the paste to a chat handler. Lines 708–730 replay the confirmation before the worker starts at lines 593–598, despite TASK claiming replay during held dispatch. src/adapters/http/routes/ui_direct_tests.rs lines 835–901 sends the explicit command and an unsupported command. Send a bare supported link through an authenticated chat entry, assert zero corresponding meeting intents, reservations and provider activity, then exercise the actual command and confirmation on that scope, replay and held leave. Align TASK with the exercised order.

Instruction lesson — Trace manual journeys from real chat ingress. A parser return cannot prove the other branches of a handler have no meeting effects.

- 2026-12-27 open on MB-P05-B1-R1.
- 2026-12-27 [MB-P05-B1-R2](agent-review-notes.md#mb-p05-b1-r2) · [fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6](logs/MB-P05-B1-R2.evidence.json). **Fixed.** ui_direct_tests.rs lines 850–1153 verifies authenticated ordinary chat with zero meeting effects, explicit confirmation replay with the original create held, native leave and exact resumed lookup and leave, released quota and no publication.

## MB-P05-B1-F07

2026-12-27 · implement-astra-reviewed-2-3 · p05 B1 implementation and final integration · B /root/reviewer (gpt-6.3-astra/high selected, worker runtime metadata unavailable) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [D1 r1](logs/MB-P05-B1-D1-r1.md) and [r2](logs/MB-P05-B1-D1-r2.md) · /home/mh/dev/openbot main · [4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496](logs/MB-P05-B1-R1.snapshot.txt). [MB-P05-B1-R1](agent-review-notes.md#mb-p05-b1-r1) · [Evidence](logs/MB-P05-B1-R1.evidence.json).

**Medium · actionable 05A recording to approval chain.** 05A lines 40–50 explicitly includes deletion of the successful recording chunks in the full Desk journey. meetings/phase_three_live_sample_tests.rs lines 1200–1219 runs one media step, checks two manifest entries, zero dispatch jobs and a call count. It never advances the recording cleanup owner or checks that the original audio objects and chunk rows disappear. The prior 03C fixture at phase_three_media_tests.rs lines 240–267 separately checks cleanup of a retained private recording. Advance the actual cleanup on the Desk recording in the literal sample journey, verify the initial scoped key and rows existed and were removed, the two exports remain readable and the exact approved email is still delivered once. Include the double finish and competing transcription once on a path that checks one ingestion and one workflow run, or link a fixture that proves the combined result.

Instruction lesson — For end-to-end proofs assert custody as well as delivery on the same captured session.

- 2026-12-27 open on MB-P05-B1-R1.
- 2026-12-27 [MB-P05-B1-R2](agent-review-notes.md#mb-p05-b1-r2) · [fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6](logs/MB-P05-B1-R2.evidence.json). **Fixed.** phase_three_live_sample_tests.rs combines a duplicate finish, competing STT claim, transcript downloads checked by digest and original chunk and key removal with the accepted and denied sample review branches.

## MB-P05-B1-F08

2026-12-27 · implement-astra-reviewed-2-3 · p05 B1 implementation and final integration · B /root/reviewer (gpt-6.3-astra/high selected, worker runtime metadata unavailable) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [D1 r1](logs/MB-P05-B1-D1-r1.md) and [r2](logs/MB-P05-B1-D1-r2.md) · /home/mh/dev/openbot main · [4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496](logs/MB-P05-B1-R1.snapshot.txt). [MB-P05-B1-R1](agent-review-notes.md#mb-p05-b1-r1) · [Evidence](logs/MB-P05-B1-R1.evidence.json).

**High · actionable 05A deletion across active STT and publication.** The 05A erasure row claims active work is fenced and the ledger drains. meetings/phase_three_media_tests.rs lines 669–700 directly calls fence_meeting_deletion_on during held STT, bypassing native authorization, creation of a durable erasure operation and cleanup. phase_four_tests.rs lines 763–833 issues DELETE before the transcribing worker starts. phase_three_publication_recovery_tests.rs lines 125–154 deletes before publication is claimed. The selected accepted CRM and mail fixtures delete after publication. None of these exercises the actual DELETE and cleanup while the respective work is held. Race native deletion against each active owner at a controlled boundary on separate connections. Cover both orders, stale completion and restart of pending cleanup without wakeups. Verify immediate denial, no new protected release, retired published content where applicable, one deletion event, drained storage and a surviving sibling.

Instruction lesson — Distinguish a state named transcribing from a running STT call. Check the complete authorized deletion path while each release is actually pending.

- 2026-12-27 open on MB-P05-B1-R1.
- 2026-12-27 [MB-P05-B1-R2](agent-review-notes.md#mb-p05-b1-r2) · [fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6](logs/MB-P05-B1-R2.evidence.json). **Fixed.** phase_three_media_tests.rs lines 1109–1266 and phase_three_publication_recovery_tests.rs lines 293–392 exercise native DELETE against active STT and publication in both orders. Checked access denial, publication retirement, permitted run count, restarted cleanup, sibling and key assertions.

## MB-P05-B1-F09

2026-12-27 · implement-astra-reviewed-2-3 · p05 B1 implementation and final integration · B /root/reviewer (gpt-6.3-astra/high selected, worker runtime metadata unavailable) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [D1 r1](logs/MB-P05-B1-D1-r1.md) and [r2](logs/MB-P05-B1-D1-r2.md) · /home/mh/dev/openbot main · [4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496](logs/MB-P05-B1-R1.snapshot.txt). [MB-P05-B1-R1](agent-review-notes.md#mb-p05-b1-r1) · [Evidence](logs/MB-P05-B1-R1.evidence.json).

**Medium · actionable 05A reaper contention.** 05A lines 70–74 require controlled competing orders. meetings/phase_four_tests.rs lines 696–731 launches two reapers and DELETE using tokio::join! and accepts either zero or one reaper success. This permits the same winner on every run with no enforced overlap. Lines 800–817 complete both reapers before calling DELETE. Exercise both manual-first and reaper-first contention using independent transactions and a controlled claim or acknowledgement barrier, with a single receipt and audit through restart. Release the barrier and drain fixture work on error.

Instruction lesson — A scheduler-dependent join and a permissive winner count do not establish both required commit orders.

- 2026-12-27 open on MB-P05-B1-R1.
- 2026-12-27 [MB-P05-B1-R2](agent-review-notes.md#mb-p05-b1-r2) · [fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6](logs/MB-P05-B1-R2.evidence.json). **Fixed.** phase_four_tests.rs lines 696–782 establishes independent lock waits, manual-first skipping and reaper-first contention, then checks single receipt, native replay, deletion event and surviving sibling.

## MB-P05-B1-F10

2026-12-27 · implement-astra-reviewed-2-3 · p05 B1 implementation and final integration · B /root/reviewer (gpt-6.3-astra/high selected, worker runtime metadata unavailable) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [D1 r1](logs/MB-P05-B1-D1-r1.md) and [r2](logs/MB-P05-B1-D1-r2.md) · /home/mh/dev/openbot main · [4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496](logs/MB-P05-B1-R1.snapshot.txt). [MB-P05-B1-R1](agent-review-notes.md#mb-p05-b1-r1) · [Evidence](logs/MB-P05-B1-R1.evidence.json).

**Medium · actionable 05B exact metric emission proof.** D1 r1 lines 31–39 and r2 require the fixed names, dimensions and values at the monitoring sink. meetings/phase_five_operations_tests.rs lines 48–52 and 116–144 inspect the SQL result directly. Lines 246–272 assert the number of gauge keys, state counts, age, depth and failure counter, leaving the names and values of provider retries and both erasure attention dimensions unchecked. The fixtures would pass with the storage and memory labels swapped or a renamed retry key. Run the sampler through the actual monitor with distinct nonzero retry and attention states, check the exact key set, fixed dimensions, values, then zeroes after settlement. Exercise memory attention separately so a permanently zero memory branch fails.

Instruction lesson — At telemetry boundaries inspect the serialized projection. SQL row checks and total key count cannot catch swapped dimensions.

- 2026-12-27 open on MB-P05-B1-R1.
- 2026-12-27 [MB-P05-B1-R2](agent-review-notes.md#mb-p05-b1-r2) · [fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6](logs/MB-P05-B1-R2.evidence.json). **Fixed.** phase_five_operations_tests.rs lines 962–1114 checks the full serialized gauge set with distinguishable retry, storage and memory values and zeroes after exact recovery. The controlled acknowledgement port for sampling is separate from the real service replay.

## MB-P05-B1-F11

2026-12-27 · implement-astra-reviewed-2-3 · p05 B1 implementation and final integration · B /root/reviewer (gpt-6.3-astra/high selected, worker runtime metadata unavailable) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [D1 r1](logs/MB-P05-B1-D1-r1.md) and [r2](logs/MB-P05-B1-D1-r2.md) · /home/mh/dev/openbot main · [4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496](logs/MB-P05-B1-R1.snapshot.txt). [MB-P05-B1-R1](agent-review-notes.md#mb-p05-b1-r1) · [Evidence](logs/MB-P05-B1-R1.evidence.json).

**Medium · actionable 05B consent and retention instructions.** 05B lines 86–89 and README invariant 1 require explicitly stating that the recorder’s consent confirmation is not independently verified. docs/deploy.md lines 1002–1006 say only that the application records and relies on it. Lines 1111–1120 suggest switching off audio retention drains existing completed audio. meetings/media.rs lines 266–276 and 470–499 read the flag for new export creation and commit. Existing retained manifest audio survives, as shown by phase_three_media_tests.rs lines 240–267, and the reaper in deletion.rs lines 247–289 uses the transcript retention deadline. Clarify the confirmation limitation, distinguish temporary chunks from already committed retained audio, and give the actual authorized removal path for existing retained audio. Check the claimed behavior against a retained completed recording after disabling that policy.

Instruction lesson — Match operator wording to the point where a policy is read, and state what changes for pre-existing artifacts.

- 2026-12-27 open on MB-P05-B1-R1.
- 2026-12-27 [MB-P05-B1-R2](agent-review-notes.md#mb-p05-b1-r2) · [fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6](logs/MB-P05-B1-R2.evidence.json). **Fixed.** docs/deploy.md around lines 1002 and 1110–1124 explains self-reported consent and previously committed audio. phase_three_media_tests.rs lines 268–307 checks retained bytes after disabling retention, native denial on deletion and object removal.

## MB-P05-B1-F12

2026-12-27 · implement-astra-reviewed-2-3 · p05 B1 architecture gate · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [MB-P05-B1-D1 r3](logs/MB-P05-B1-D1-r3.md) · /home/mh/dev/openbot main · 4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496. [MB-P05-B1-AR3](agent-review-notes.md#mb-p05-b1-ar3), related [F03](#mb-p05-b1-f03).

**Medium · actionable recovery decision defect.** D1 r3 lines 16–29 and 32–39 allow resetting an unfenced failed writer-fence job for the current generation on an in-person meeting. That scope includes an obligation whose ownership has passed to chunk purge. In src/adapters/persistence/meetings/recording.rs lines 352–354, 790–805 and 982–990 a repaired upload can leave a detached writer and a failed fence_capture_uploads job before recording ends. Cancelling via admission.rs lines 868–883 cancels only pending or leased writer-fence jobs, leaving the failed row in place, and enqueues purge_objects. The purge now covers all these writers (recording.rs lines 596–619). Claims and liveness at lines 919–930 and 962–971 exclude fence_capture_uploads on cancelled sessions. A reset would appear successful and leave a permanently pending, unclaimable job in operations.rs lines 28–38, even after purge completed.

Specify how cancelled or superseded writer obligations leave the failed inventory, and prevent retained redrive from reporting recovery of an unclaimable job. Verify a failed detached writer followed by native cancellation, late attempted redrive and successful purge. Check the reverse order too. Preserve writer settlement before key removal and assert no permanently failed or pending duplicate after the purge.

Instruction lesson — Compare operator eligibility with the actual worker predicate after each custody transition, including cancellation before the deletion fence.

- 2026-12-27 open on MB-P05-B1-D1 r3. F03 implementation remains pending.
- 2026-12-27 [MB-P05-B1-AR4](agent-review-notes.md#mb-p05-b1-ar4) at unchanged R1 digest. **Fixed at decision level** by [D1 r4](logs/MB-P05-B1-D1-r4.md). The redrive requires eligibility under the current worker predicate. Cancellation retires failed, pending and leased fence rows and transfers unresolved writers intact to purge. The planned competing orders check this handoff. Implementation evidence for F03 and F12 remains due.
- 2026-12-27 [MB-P05-B1-R2](agent-review-notes.md#mb-p05-b1-r2) · [fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6](logs/MB-P05-B1-R2.evidence.json). **Fixed.** meetings/admission.rs lines 876–883 retires pending, leased and failed superseded fences. recording.rs lines 911–970 and operations.rs use shared eligibility. phase_five_cleanup_tests.rs lines 244–380 proves detached-writer recovery and both ordered cancellation races through purge and settlement. phase_three_media_tests.rs lines 812–837 checks current policy and the retained provider test checks departure order.
