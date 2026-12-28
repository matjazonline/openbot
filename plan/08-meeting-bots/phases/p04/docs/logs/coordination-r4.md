# Plan coordination for 08-meeting-bots

- Authority at /home/mh/dev/openbot/plan/08-meeting-bots/COORDINATION.md
- Writer /root in session 01a2b3f1-1e8f-7e62-8709-b8b0bf092a8d at /home/mh/dev/openbot
- Revision 4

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
