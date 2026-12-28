# MB-P04 • Desk and Room UI, private recorder and uploads, transcript sharing, downloads, deletion and retention

Implement plan/08-meeting-bots with architecture and implementation best practices, only run targeted tests. Workflow implement-astra-reviewed-2-3. Follow ../../../README.md D1–D5, phase 04 original cards and the phase 05 focused matrix. One sequential phase batch. No full suite.

- Records at /home/mh/dev/openbot/plan/08-meeting-bots/phases/p04/docs. Root /root gpt-6.3-astra high per session metadata, /root/author gpt-6.2-sol xhigh and /root/reviewer gpt-6.3-astra high explicitly selected, worker runtime metadata and host compaction threshold unavailable.
- Worktree /home/mh/dev/openbot main, phase start, review base and HEAD e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418. Preserve all earlier uncommitted work, identified in logs/start.txt. Accepted predecessor MB-P03-B1-R3 at 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d, see plan/08-meeting-bots/phases/p03/docs/HANDOFF.md. Exact exclusions for every snapshot are plan/08-meeting-bots/COORDINATION.md plan/08-meeting-bots/phases/p01/docs plan/08-meeting-bots/phases/p02/docs plan/08-meeting-bots/phases/p03/docs plan/08-meeting-bots/phases/p04/docs plan/08-meeting-bots/phases/p05/docs.
- Authority /home/mh/dev/openbot/plan/08-meeting-bots/COORDINATION.md revision 5. MB-I01 r1, MB-C001 r1 and MB-C002 r1 acknowledged. Apply the p02 capture writer safeguards before any consumer or cleanup work. Pinned at logs/coordination-r5.md.
- Owned scope covers Desk and Room UI, private recorder and uploads, transcript sharing, downloads, deletion and retention. Cargo serialized on shared checkout. Disposable local PostgreSQL prefix mb08_p04_ and ephemeral loopback ports. No commits, deployment, external messages or production resets.
- Implementation, review, verification and acceptance pending. Next action is the author's contract inventory, decisions and verification mapping. Final phase gate includes affected named families, path gates, fresh migration and SQLx preparation on schema or query changes, offline compilation, formatting and whitespace.


MB-P04-B1-D1 r1 pinned for AR1 review. Awaiting independent design gate. Coordination r5 and starting digest unchanged.

MB-P04-B1-AR1 requires changes for F01–F06 at design level. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r5 unchanged.

MB-P04-B1-D1 r2 pinned for AR2 review of F01–F06. Coordination r5 and starting digest unchanged.

MB-P04-B1-AR2 passed D1 r2 and closed F01–F06 at design level. Next action is implementation and verification of 04A–B. Coordination r5 and starting digest unchanged.

MB-P04-B1-R1 frozen at ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. Initial HEAD and exclusions unchanged, coordination r5 matched. Evidence and assertion mapping in TASK and logs/MB-P04-B1-R1.evidence.json. 25 targeted host checks and one teardown replay, 8 source module, 9 memory and 12 Chromium checks passed. Pending independent review of 04A–B and evidence gaps.

MB-P04-B1-R1 requires changes for F07–F19. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r5 unchanged.

AR3 reopened for D1 r3 on F14 and stable calendar identity. Coordination r5 unchanged. digest: 14f994b19ed1d292c2c3d061570e68b01e0ba22254742d23075397a04a0af9c1

AR3 passed D1 r3. Resume F07–F19 corrections including F14. Coordination r5 unchanged. digest: 14f994b19ed1d292c2c3d061570e68b01e0ba22254742d23075397a04a0af9c1

MB-P04-B1-R2 frozen at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. Initial HEAD and exclusions unchanged, coordination r5 matched. Evidence and assertion mapping in TASK and logs/MB-P04-B1-R2.evidence.json. 54 focused cases and four correction cases passed, plus 19 browser cases and 20 memory checks. Fresh host and service SQLx and offline compilation passed. Pending independent correction review for F07–F19.

MB-P04-B1-R2 requires changes for F15 and F18. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r5 unchanged.

MB-P04-B1-R3 frozen at 95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f. Initial HEAD and exclusions unchanged, coordination r5 matched. Evidence and assertion mapping in TASK and logs/MB-P04-B1-R3.evidence.json. 11 targeted host tests, 20 Chromium and the independent Chromium reproduction passed. SQLx cache unchanged, offline test build passed. Pending independent correction review for F15 and F18.

## Accepted in phase p04

MB-P04-B1-R3 passed independent review at 95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f. Root recomputed the snapshot and validated logs/MB-P04-B1-R3.evidence.json with the original exclusions. Coordination r5 and MB-I01 r1 unchanged. See REVIEW.md, agent-review-notes.md and agent-review-findings.md for dispositions. No open findings. 04A–B verified in R2 and R3 including 20 Chromium, 20 memory-service and 11 final focused host checks. F01–F19 closed. MB-C001 r1 and MB-C002 r1 satisfied for writer custody and derivative erasure. Carry Google metadata scope and erasure limitations into p05 operations. MB-C003 r1 for setup and calendar ID lookups in p05.
Next action is p05. No integration, commit, deployment or live provider claim.
Phase p04 disposable databases removed after acceptance.
