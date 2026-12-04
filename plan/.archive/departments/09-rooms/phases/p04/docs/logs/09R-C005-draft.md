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
