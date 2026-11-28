# Plan coordination: 09-rooms

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

- Authority: /Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/09-rooms/COORDINATION.md
- Writer: Claude Code root session in `/Users/mac02/orca/workspaces/openbot/plan08_ph1` (branch `plan08_ph1`),
  workflow implement-opus-reviewed-2_4, started 2026-11-25.
- Revision: 22

## Plan-wide instructions

r1 (2026-11-25): No additional instructions. The plan documents and repository instructions apply. The user
authorized running p01 and then continuing through p02–p06 in order in this worktree ("p01 then continue in
order"). Phases run sequentially; each later phase starts from the accepted artifact of the one before. Plan 08
is accepted in phase through p04 and committed (`5e363a06`); its unavailable gates are listed in the 08 p04
completion record and do not block this plan.

## Phase directory

| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| p01 | root (this session) | `/Users/mac02/orca/workspaces/openbot/plan08_ph1` | `plan/09-rooms/phases/p01/docs/TASK.md`, `HANDOFF.md` |
| p02 | root (this session) | `/Users/mac02/orca/workspaces/openbot/plan08_ph1` | `plan/09-rooms/phases/p02/docs/TASK.md`, `HANDOFF.md` |
| p03 | root (this session) | `/Users/mac02/orca/workspaces/openbot/plan08_ph1` | `plan/09-rooms/phases/p03/docs/TASK.md`, `HANDOFF.md` (accepted in phase r18) |
| p04 | root (this session) | `/Users/mac02/orca/workspaces/openbot/plan08_ph1` | `plan/09-rooms/phases/p04/docs/TASK.md`, `HANDOFF.md` (accepted in phase r22) |

## Cross-phase notices

### 09R-C001 / r1
- State: superseded by r2
- Origin: p01, gate 09R-P01-D1 r1 D1.6 (`phases/p01/docs/TASK.md`).
- Targets: p03.
- Instruction/change: p01 makes the `room_members` row the single source of room membership; its deletion (use
  case, principal demotion, root-membership cascade, room/company teardown) revokes grants in the database.
  p03 must make that same deletion also disable the agent's room response binding, cancel its queued/active
  turns, and stop discussions initiated under a removed human's membership, on every deletion path (not only the
  use case). Rejoin must not revive them.
- Dependencies/order: p01's accepted roster/grant schema. Blocks p03 batch 03A/03C acceptance.
- Evidence/review: p01 TASK D1.6; B's gate pass (pending).
- Verification: p03 extends `room_membership_competing_` with turn admission vs removal and `room_retirement_`
  with binding/turn/discussion cancellation on demotion and roster removal.
- Responses: p03 -> answered under r2.

### 09R-C001 / r2
- State: active (gate 09R-P01-D1 r2 PASS, `09R-P01-D1-R2-N1`, 2026-11-25); supersedes r1 (r1 text above retained).
- Origin: p01 gate 09R-P01-D1 r2 (F3).
- Targets: p03.
- Instruction/change: r1, plus: retirement (member removal, agent/account deletion) deletes roster rows through the
  demotion trigger without taking the channel gate. p03's turn admission and publication must therefore recheck
  the live `room_members` row inside their own transaction (lock it `FOR KEY SHARE`, or refuse), not rely on the
  gate/revision alone.
- Dependencies/order: as r1.
- Evidence/review: p01 TASK "Gate 09R-P01-D1 r2" F3; B's gate pass (pending).
- Verification: as r1, plus a turn admitted/published after a competing retirement is refused.
- Responses: p03 -> accepted (gate 09R-P03-D1 r3 PASS: D1.10 roster-deletion trigger, D1.6/D1.8 tenure rechecks, r3 F11 live author check); r18: **satisfied** — p03 accepted in phase at `977fdd1f…033b` (retirement and `room_membership_competing_` tests, p03 TASK mappings).

### 09R-C002 / r1
- State: active (2026-11-25).
- Origin: p01 batch review 09R-P01-B1-R1, finding `09R-P01-B1-R1-F1` (verification gap p01 cannot close).
- Targets: p03.
- Instruction/change: no contract change. p01 consolidated reviewer eligibility onto
  `notification_principal_can_view` and proves the read rule's copies agree on desks and rooms
  (`room_authorization_equivalence_matrix`), but no workflow run, turn or notice can exist on a room before p03.
  p03 must cover, on a room run: `workflow_follow_reviewer_eligible` (member vs removed member vs admin) and
  `ThreadActivityReader::inspectable_runs`, plus a roster removal racing a room notice/turn delivery.
- Dependencies/order: p01 accepted artifact.
- Evidence/review: p01 TASK "B1 correction for 09R-P01-B1-R1"; manifest `logs/09R-P01-B1-R2.evidence.json` (NOT EXERCISED entry).
- Verification: p03 tests named in its mapping against this notice.
- Responses: p03 -> accepted (gate 09R-P03-D1 r3: room-run reviewer eligibility, inspectable_runs, removal racing publication in B1); r18: **satisfied** — p03 accepted in phase at `977fdd1f…033b` (`room_run_reviewer_eligibility_…`, `room_membership_competing_removal_and_publication_…`).

### 09R-C003 / r3
- State: active (r1: gate 09R-P02-D1 r3 PASS, `09R-P02-D1-R3-N1`; r2 adds item 5 from p02 batch finding
  `09R-P02-B1-R1-F1`; r3 (from p02 B1-R2 `09R-P02-B1-R2-F2/F3/S1/S2`) amends items 1, 3, 5 and adds item 6,
  2026-11-25).
- Origin: p02 gate D1 (D1.6, D1.7, F5.5).
- Targets: p03 (items 1–5) and p05 (the composer part of 3, and 6).
- Instruction/change:
  1. Agent recipients: p03 adds a bounded `recipients` (principal ids) field to the existing response/publication
     contract (`ChannelReplyContract` / publication draft) for room turns, passes it to p02's `RoomAddressing`
     (agent origin, `mention_source='structured'`, validated as members, self dropped, ≤ 16), and renders recipients
     as mentions. Model prose, recalled history and tool output are never a recipient source. The workflow writer
     today writes its room header with `room_addressing::record_workflow_message_on` (origin from the stored role,
     `mention_source='none'`, `ON CONFLICT DO NOTHING`), not `record_on`: p03 replaces that call for room turns with
     `record_on` carrying the run's author and recipients — never a second header or addressees under a `none`
     header.
  2. Room turn admission skips intents whose outcome is `matched` (consumed by a reply wait); a wait answer never
     also admits a room turn.
  3. Wait correlation for product replies: p02 removes the `/ui/reply` latest-message fallback for rooms, so a room
     reply correlates to a parked wait only through an explicit `reply_to_message_id`. p03 tests a room wait answered
     by an explicit product reply and by email; p05's composer sends the explicit reply target and shows it. The
     composer's structured `mentions` are byte offsets of `text_body` exactly as the server receives it (form
     encoding turns textarea newlines into CRLF); the server moves them across its invisible-character
     sanitisation itself (`sanitized_mention_spans`).
  4. p03 adds the room-run `room_reply_wait_` case (double admission, competing answers) p02 records NOT EXERCISED.
  5. Origin cases p02 cannot reach with its fixtures: (a) an **agent-authored** workflow-writer message into a room
     (agent tool call or a room run's final reply; `record_workflow_message_on` takes the `role = 'agent'` branch) —
     p03's room-turn tests assert its header is `agent` (`mention_source` `none`, or `structured` once item 1 lands);
     p02 asserts the `system` branch (`room_origin_workflow_writer_…`) and agent origin through a relay
     (`room_origin_relay_…`). (b) If p03 makes any agent notice reach a room (today notices target a principal inbox
     only, `agent_notice_message.rs`), assert a `system` header. (c) Agent non-recursion on replies: an agent
     message (relay, tool-call send, or a turn's final reply) that answers a person member's room message, with
     that member's real `@handle` in its body, stores an `agent` header with no `reply` and no `mention`
     addressee. p02 proves the mention half only (`room_origin_relay_…`, `room_origin_workflow_writer_…`, a room
     with a person member named in the body). For (a), cover a tool-call `message.send` as well as a final reply.
  6. (p05, 05B.2) Email standing on room threads: an email reply into a room thread from a room member who is not
     yet a party to that thread is refused as `ThreadInjection` (`authorize_thread_injection` checks thread
     parties, not the roster). p05 decides whether room membership confers standing for email replies and tests
     it under `room_transport_`. Also: a refused over-addressed email (`TooManyAddressees`) gets a 550 over SMTP
     but no feedback on Resend (filed `NotMessage`) or SendGrid (`processed: false`); p05 gives it a bounce or its
     own ignore reason, or documents it.
- Dependencies/order: p02 accepted addressing storage (`room_message_addressing`, `room_message_addressees`).
- Evidence/review: p02 TASK "Gate 09R-P02-D1 r2".
- Verification: p03 mapping names tests for 1–5; p05 for the composer part of 3 and for 6.
- Responses: p03 -> accepted for items 1–5 (gate 09R-P03-D1 r3 "Coordination dispositions"; 5(b): p03 routes no agent notice into rooms); r16: p03 hands **item 3's email half** to p05 — after gate 09R-P03-D1 r6 G1 a room question is an internal conversation entry with no email, so there is nothing to answer by email until p05 brings email to rooms; p03 tests the explicit product reply (`room_reply_wait_…`). p05 -> pending (now also: a room wait answered by email, under `room_transport_`).

### 09R-C004 / r1
- State: active (r21, 2026-11-26: p04 B1 accepted, recheck `09R-P04-B1-R2-N1` PASS).
- Origin: p04 gate 09R-P04-D1 r4 (D1.3, D1.6, D1.7, D1.12) and B1 review dispositions (G6, `09R-P04-B1-R2-N1`).
- Targets: p05.
- Instruction/change:
  1. Inspection rendering (D1.7): `ChannelUseCases::room_discussions(viewer, company, room, thread)` (newest 50
     discussions of a room thread: state, stop reason, deadline, turns used/left, settled and reserved tokens,
     `allowance_left`, per-turn state/reason) has no caller yet. p05 renders it in the room thread view. Label
     `allowance_left` as the discussion's remaining allowance (128,000 per discussion, input+output); a single call
     also reserves up to the model's maximum output (16,384 by default), so a small remainder can stop the next
     call.
  2. G6 (carried from p04): with that caller, add the authorization test — a viewer who cannot read the room gets
     not found (the use case reads through `get_readable_channel` and requires `is_room`).
  3. Pause/resume routes: `set_room_thread_paused` (person room participant with `participate`, or the owner) has
     no route yet; p05 exposes it with the thread view.
  4. Release model for room replies (D1.3 correction): a workflow reply into a room thread is an internal room entry
     (`knowledge_message.sql`, `in_room` → `internal` clearance); readers are protected at read time (per-viewer UI
     redaction, the room-mention notice guard). Any room transport p05 adds (email copies of room messages, email
     replies into rooms, notifications carrying bodies) must check each recipient's live level against the
     message's `access_level` at delivery — the release check no longer does it for room replies.
- Dependencies/order: p04 B1 accepted (this revision).
- Evidence/review: p04 TASK "Gate 09R-P04-D1", "B1-R1 corrections (round 2)"; `logs/09R-P04-D1-r4-decision-text.md`.
- Verification: p05 mapping names tests for 1–4 (4 under `room_transport_`).
- Responses: p05 -> pending.

### 09R-C005 / r1
- State: active (r22, 2026-11-26: p04 accepted in phase).
- Origin: p04 B2 review `09R-P04-B2-R1` (F2, F4, S1) and gate 09R-P04-D2 r2.
- Targets: p05 (item 1), p06 (items 2–4).
- Instruction/change:
  1. Archive copy (p05): the archive refusal now counts unfinished runs **and open agent discussions** on the
     subtree's desks and rooms (`open_work_text`, "unfinished run(s) or agent discussion(s)"), and cancel-and-archive
     also ends the subtree rooms' pending turns and open discussions (`unit.archived`). The department page's
     "Cancel open runs and archive" button and its help text should say so.
  2. Lock inversion (p06, owner of the final gate; no change was made in 04C): an archive locks its actor's principal
     `FOR UPDATE` (`company_level_authority::lock_team`) before the subtree channels' gates, while an inbound message
     takes its channel's gate shared and then checks its author key (`messages.author_principal_id` → `principals`).
     When the archiving person posts into a subtree desk or room at the same moment, one side fails whole: the
     archive by its 1 s lock budget (`DatabaseTimeout`), or the inbound by `deadlock detected` (reviewer probe,
     `p04/docs/logs/b2-r1-reviewer-lock-probe.txt`). Pre-existing 08 order, shared by desks; safe but spurious. p06
     decides whether to reorder (`lock_team` taking principals `FOR NO KEY UPDATE`, or gates before principals) or to
     record it as accepted, with a competing test either way.
  3. Branching-cycle test (p06): `room_discussion_limits_a_branching_cycle_stops_at_the_shared_allowance_and_a_new_request_starts_afresh`
     ends a `run_until` window once three turns complete; shutdown drops the room pass mid-admission, the orphaned
     claim's lease is 60 s and the next window 30 s, so the next queued turn can wait past it (worse under host load).
     Fix the test (one window over the whole cycle, or wait out the lease) before the final gate.
  4. Watch item (p06): `cloudroom_e2e_cut_points_reconstruct_server_plugin_and_workers_without_blind_native_retry`
     (local agents; 15 s inner timeouts, >60 s inside the `room_` family) timed out (`Elapsed`) in three of the four
     `scripts/stack-budget.sh --offline -- room_` family runs since p04 B2 began, against none of B1's five family
     logs, and passed alone each time (32.7 s, 34.6 s). Cause not isolated (likely family load). p06's full gate will
     meet it: isolate the cause or fix the test's waits before the gate.
- Dependencies/order: p04 accepted (this revision).
- Evidence/review: p04 TASK "B2-R1 corrections (round 2)", "B2 checks"; `logs/09R-P04-D2-r2-decision-text.md`.
- Verification: p05 mapping names the copy change; p06 mapping names the decision and test for 2 and the fixed test
  for 3.
- Responses: p05 -> pending; p06 -> pending.

r2 (2026-11-25): p01 registered; 09R-C001 r1 proposed by p01 gate D1.
r3 (2026-11-25): 09R-C001 r2 proposed (gate D1 r2, F3).
r4 (2026-11-25): gate 09R-P01-D1 r2 passed; 09R-C001 r2 active (target p03, response pending).
r5 (2026-11-25): 09R-C002 r1 active (target p03): room-run verification deferred from p01 B1-R1-F1.
r6 (2026-11-25): p01 accepted in phase at digest `9de20481…ca6e` (uncommitted, base `a2884c8d`); p02 starts on it.
r7 (2026-11-25): p02 registered (starts on p01's accepted artifact); no notices target p02.
r8 (2026-11-25): 09R-C003 r1 proposed by p02 gate D1 r2 (targets p03, p05).
r9 (2026-11-25): gate 09R-P02-D1 r3 passed; 09R-C003 r1 active (targets p03, p05).
r10 (2026-11-25): 09R-C003 r2 (item 5: agent-authored writer origin and room notices → p03), from `09R-P02-B1-R1-F1`.
r11 (2026-11-25): 09R-C003 r3 (items 1, 3, 5 amended; item 6 to p05), from p02 B1-R2 findings.
r12 (2026-11-25): p02 B1 (02A + 02B) accepted in phase at digest `1da09267…37cd` (uncommitted); p02 B2 (02C) starts.
r13 (2026-11-25): p02 accepted in phase at digest `a94032b7…f275` (uncommitted, base `a2884c8d`); schema adds room_members.id and notification_events.room_member_id (gate r4/r5). p03 starts on it.
r14 (2026-11-25): p03 registered (starts on p02's accepted artifact `a94032b7…f275`); applicable notices 09R-C001 r2, 09R-C002 r1, 09R-C003 r3 (items 1–5) — p03 responses pending.
r15 (2026-11-25): gate 09R-P03-D1 passed at r3; p03 accepts 09R-C001 r2, 09R-C002 r1 and 09R-C003 r3 items 1–5 (dispositions in p03 TASK). p03 B1 starts.
r16 (2026-11-25): p03 response on 09R-C003 amended (finding `09R-P03-B1-R1-F3`): item 3's email half moves to p05; p03 keeps the product-reply half.
r17 (2026-11-25): p03 B1 (03A + 03B) accepted in phase at digest `8f4fa3be…16e3` (uncommitted, base `a2884c8d`; review 09R-P03-B1-R3-N1 PASS); p03 B2 (03C) starts on it.
r18 (2026-11-26): p03 accepted in phase at digest `977fdd1f…033b` (uncommitted, base `a2884c8d`; B1 R3 PASS, B2 R2 PASS `09R-P03-B2-R2-N1`). 09R-C001 r2 and 09R-C002 r1 satisfied by p03. 09R-C003 r3 stays active for p05 (item 3's composer and email halves, item 6). Schema adds the B2 enqueue allowance/deadline and `room_discussions_due`. p04 starts on this artifact.
r19 (2026-11-26): p04 registered (starts on p03's accepted artifact `977fdd1f…033b`); no notices target p04.
r20 (2026-11-26): gate 09R-P04-D1 passed at r4 (p04 B1). User decisions: discussion token allowance 128,000; no room per-call cap, history trimmed to fit the model and the remaining allowance. Schema adds room_discussions state `exhausted` and the `model_usage_calls(company_id, root_run_id)` index. p05 will receive a notice for D1.7 inspection rendering at p04 acceptance.
r21 (2026-11-26): p04 B1 (04A + 04B) accepted in phase at digest `6543a621…c265` (uncommitted, base `a2884c8d`; recheck `09R-P04-B1-R2-N1` PASS). Room replies are now internal releases (D1.3 correction, `knowledge_message.sql`). 09R-C004 r1 active (target p05: inspection rendering, G6 authorization test, pause routes, recipient-level checks for any room transport). p04 B2 (04C) starts on this artifact.
r22 (2026-11-26): p04 accepted in phase at digest `727dabd7…5c58` (uncommitted, base `a2884c8d`; B2 recheck `09R-P04-B2-R2-N1` PASS). Schema adds `room_discussions.goal_unit_id` (set once to a live goal, fixed; delete guard and FK) and `room_enqueue_turns` refuses `unit.archived`; archive counts open room discussions and cancel-and-archive ends subtree room turns and discussions `unit.archived`; pause/resume refused on an archived unit. 09R-C005 r1 active (p05: archive copy; p06: lock inversion, branching-cycle test fix, local-agent family timeout). 09R-C004 r1 stays active for p05. p05 starts on this artifact.
