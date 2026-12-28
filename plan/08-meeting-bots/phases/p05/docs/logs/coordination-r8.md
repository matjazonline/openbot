# Plan coordination for 08-meeting-bots

- Authority at /home/mh/dev/openbot/plan/08-meeting-bots/COORDINATION.md
- Writer /root in session 01a2b3f1-1e8f-7e62-8709-b8b0bf092a8d at /home/mh/dev/openbot
- Revision 8

## Plan-wide instructions

MB-I01 r1. Work sequentially through p01–p05 on main. Follow the plan decisions and each predecessor's accepted handoff. The user's targeted tests only instruction replaces the full suite in 05B. Use isolated disposable database fixtures.

## Phase directory

| Phase | Owner | Worktree | Records |
| --- | --- | --- | --- |
| p01 | /root | /home/mh/dev/openbot | /home/mh/dev/openbot/plan/08-meeting-bots/phases/p01/docs/{TASK,HANDOFF}.md |
| p02 | /root | /home/mh/dev/openbot | /home/mh/dev/openbot/plan/08-meeting-bots/phases/p02/docs/{TASK,HANDOFF}.md |
| p03 | /root | /home/mh/dev/openbot | /home/mh/dev/openbot/plan/08-meeting-bots/phases/p03/docs/{TASK,HANDOFF}.md |
| p04 | /root | /home/mh/dev/openbot | /home/mh/dev/openbot/plan/08-meeting-bots/phases/p04/docs/{TASK,HANDOFF}.md |
| p05 | /root | /home/mh/dev/openbot | /home/mh/dev/openbot/plan/08-meeting-bots/phases/p05/docs/{TASK,HANDOFF}.md |

## Cross-phase notices

### MB-C001 / r1

- State active after MB-P02-B1-AR3. Origin p02, MB-P02-B1-F07 and [D1 r3](phases/p02/docs/logs/MB-P02-B1-D1-r3.md).
- Targets p03, p04 and p05. Effective with the accepted p02 implementation, before any capture consumer or erasure changes.
- Read only verified sealed attempts. The upload session is secret and confined to the storage adapter and encrypted attempt record. Preserve every unresolved writer until confirmed remote completion or cancellation. Do not account for a key as erased until every writer is fenced and the object removed. Enable in-person capture only with a backend supporting this protocol.
- Verify p03 sealed reads and activation, p04 erasure racing a delayed writer, and p05 end-to-end cleanup and capability isolation. See [AR3 evidence](phases/p02/docs/logs/MB-P02-B1-AR3-evidence.md).
- Responses pending from p03, p04 and p05.
- Revision 3 • [p02 R3](phases/p02/docs/REVIEW.md) is accepted. [p03](phases/p03/docs/TASK.md) acknowledges MB-C001 r1 for sealed reads and activation. p04 and p05 pending.
- Revision 4 • [p03 R3](phases/p03/docs/REVIEW.md) satisfied MB-C001 r1. [p04](phases/p04/docs/TASK.md) acknowledges it for erasure and activation. p05 pending.

### MB-C002 / r1

- State active after [MB-P03-B1-R3](phases/p03/docs/REVIEW.md). Origin [p03 D1 r1–5](phases/p03/docs/TASK.md) and implementation review fixes.
- Targets p04, p05 before any downstream changes. Apply current authority on protected derivatives through release. Use the p03 scoped lineage and writer retirement contracts for erasure. Preserve accepted-effect evidence without renewed delivery authority. Prove with read and deletion races in p04.
- In p05 test and document the literal sample with a tool-free drafting agent, optional CRM, the exact approved email and the expiry path. Verify remote and local capture activation, including the live-only limitation.
- [p04](phases/p04/docs/TASK.md) acknowledges MB-C002 r1. p05 pending.
- Revision 6 • [p04 R3](phases/p04/docs/REVIEW.md) satisfied MB-C001 r1 and MB-C002 r1. [p05](phases/p05/docs/TASK.md) acknowledges both for activation, erasure and workflow journeys.

### MB-C003 / r1

- State active after [MB-P04-B1-R3](phases/p04/docs/REVIEW.md). Origin [p04 D1 r3](phases/p04/docs/logs/MB-P04-B1-D1-r3.md).
- Target p05 setup, calendar journeys and operator guidance. Ensure the provider profile covers the approved Google calendar metadata scope for named ID canonicalization. Retain the verified Outlook metadata path, current authority checks and erasure suppression contract.
- Verify against the production manifests and the integrated calendar journey. Document the actual authorization requirements and erasure limits.
- [p05](phases/p05/docs/TASK.md) acknowledges MB-C003 r1.

## Combined acceptance

Revision 8 records dispositions only. No instructions or notice requirements changed since r7. [P05 R3](phases/p05/docs/REVIEW.md) satisfies MB-I01 r1 and MB-C001, MB-C002 and MB-C003 r1 for the integrated tree. [Evidence and limitations](phases/p05/docs/TASK.md) include source-specific cleanup, the literal tool-free sample, the named-calendar contract and targeted verification. No pending responses.
