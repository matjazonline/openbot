# MB-P05 • integrated journeys, setup and shutdown, metrics, samples, operator documentation and final targeted verification

Implement plan/08-meeting-bots with architecture and implementation best practices, only run targeted tests. Workflow implement-astra-reviewed-2-3. Follow ../../../README.md D1–D5, phase 05 original cards and the phase 05 focused matrix. One sequential phase batch. No full suite.

- Records at /home/mh/dev/openbot/plan/08-meeting-bots/phases/p05/docs. Root /root gpt-6.3-astra high per session metadata, /root/author gpt-6.2-sol xhigh and /root/reviewer gpt-6.3-astra high explicitly selected, worker runtime metadata and host compaction threshold unavailable.
- Worktree /home/mh/dev/openbot main, phase start, review base and HEAD e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418. Preserve all earlier uncommitted work, identified in logs/start.txt. Accepted predecessor MB-P04-B1-R3 at 95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f, see plan/08-meeting-bots/phases/p04/docs/HANDOFF.md. Exact exclusions for every snapshot are plan/08-meeting-bots/COORDINATION.md plan/08-meeting-bots/phases/p01/docs plan/08-meeting-bots/phases/p02/docs plan/08-meeting-bots/phases/p03/docs plan/08-meeting-bots/phases/p04/docs plan/08-meeting-bots/phases/p05/docs.
- Authority /home/mh/dev/openbot/plan/08-meeting-bots/COORDINATION.md revision 7. MB-I01 r1, MB-C001 r1, MB-C002 r1 and MB-C003 r1 acknowledged. Apply the p02 capture writer safeguards before any consumer or cleanup work. Pinned at logs/coordination-r7.md.
- Owned scope covers integrated journeys, setup and shutdown, metrics, samples, operator documentation and final targeted verification. Cargo serialized on shared checkout. Disposable local PostgreSQL prefix mb08_p05_ and ephemeral loopback ports. No commits, deployment, external messages or production resets.
- Implementation, review, verification and acceptance pending. Next action is the author's contract inventory, decisions and verification mapping. Final phase gate includes affected named families, path gates, fresh migration and SQLx preparation on schema or query changes, offline compilation, formatting and whitespace.


MB-P05-B1-D1 r1 pinned for AR1 review. Awaiting independent design gate. Coordination r7 and starting digest unchanged.

MB-P05-B1-AR1 requires changes for F01 and F02 at design level. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r7 unchanged.

MB-P05-B1-D1 r2 pinned for AR2 review of F01 and F02. Coordination r7 and starting digest unchanged.

MB-P05-B1-AR2 passed D1 r2 and closed F01–F02 at design level. Next action is implementation and verification of 05A–B and integrated journeys. Coordination r7 and starting digest unchanged.

MB-P05-B1-R1 frozen at 4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496. Initial HEAD and exclusions unchanged, coordination r7 matched. Evidence and assertion mapping in TASK and logs/MB-P05-B1-R1.evidence.json. 155 targeted tests and separately exercised real memory integration, eight module tests, 20 meeting and three workflow browser checks passed. Fresh SQLx preparation and offline compilation passed. Pending independent final integration and batch review.

MB-P05-B1-R1 requires changes for F03–F11. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r7 unchanged.

AR3 reopened for D1 r3 on F03 and retained-meeting cleanup. Coordination r7 unchanged. digest: 4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496

MB-P05-B1-AR3 requires changes for F12 at design level. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r7 unchanged.

AR4 requested for F12 and D1 r4. Coordination r7 unchanged. digest: 4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496

AR4 passed D1 r4 and closed F12 at design level. Resume F03–F11 corrections. Coordination r7 unchanged. digest: 4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496

MB-P05-B1-R2 frozen at fdd5f2488f989b8322fa03174aab8c245b3df871130b3f1a38f570b2f298cbb6. Initial HEAD and exclusions unchanged, coordination r7 matched. Evidence and assertion mapping in TASK and logs/MB-P05-B1-R2.evidence.json. 163 targeted tests across all cards, separately mounted real memory integration, 14 correction cases, deployed CLI invocation on isolated test fixtures, 20 Chromium meeting cases and prior 3 sample browser checks. Fresh SQLx preparation and offline compilation passed. Pending independent correction and integration review for F03–F12.

MB-P05-B1-R2 requires changes for F03 deletion and competing operator verification. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r7 unchanged.

## Completion checkpoint

Sequential whole-plan request covers all 13 cards, with targeted tests only. No commit, deployment, production reset or external notification. Independent prior implementation passes are MB-P01-B1-R2, MB-P02-B1-R3, MB-P03-B1-R3 and MB-P04-B1-R3 in each phase's REVIEW.md and HANDOFF.md. P05 R2 passed the 163 host and separate memory-service cases but requires the F03 correction above. Use the same author/reviewer handles. Wait for author's R3, ensure independent explicit integrated PASS and compare snapshot, coordination and evidence hashes again before acceptance. Keep all records. Disclose no live provider/cloud checks, live-only policy, reset-only schema, independently deployed self-hosted worker and Google metadata scope. Native light and dark screenshots are in p04 docs/logs/meetings-mobile-{light,dark}.png.

Owned temporary workspace /tmp/mb08.dZn2DnIO, Docker mb08-pg-01a2b3f1 (a20e97d89d13, primary targeted fixture, loopback 32768) and mb08-p04-memory-01a2b3f1 (ca8671de05cd, pgvector). Author will confirm cleanup list. Preserve source, evidence, and normal Cargo cache. Close no unrelated processes. The host does not expose a live compaction setting. The last reported input sample was 190062 tokens out of 258400 at 2026-12-27 21:24 UTC.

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
