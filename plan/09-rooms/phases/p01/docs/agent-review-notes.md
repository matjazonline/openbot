# 09R-P01 reviewer notes (B)

## 09R-P01-D1-R1-N1 — architecture gate 09R-P01-D1 r1

### Identity

- Date 2026-11-25; workflow `implement-opus-reviewed-2_4`; reviewer B = Fable 5.2 (assignment: medium effort; fresh
  agent, no fork). Records: `TASK.md` (section "Gate 09R-P01-D1 r1"), `REVIEW.md`, findings
  `agent-review-findings.md`.
- Phase p01 (`09R-P01`), batch B1 = 01A + 01B, stage: architecture gate (pre-implementation), gate `09R-P01-D1`,
  decision revision **r1**. Decision text as reviewed: `logs/09R-P01-D1-r1-decision-text.md` (TASK.md sha256
  `11509e51e36c19414c4062ee81f92a76db86c69082ad0be9423bae15c4df110f`).
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`; phase start = review base = HEAD
  `a2884c8d`; artifact digest `ddad395efbd15dac08aa5ee32f51734bf09803aef19114f2d162386f98bad7f5` with exclusions
  `plan/09-rooms/phases/p01/docs plan/09-rooms/COORDINATION.md .trail/learnings`. No implementation diff.
- Coordination: `plan/09-rooms/COORDINATION.md` revision 2; plan-wide instruction r1; notice 09R-C001 r1 (proposed,
  target p03). Immutable copy `logs/09R-P01-coordination-r2.md`.
- Freshness: digest, HEAD and `diff COORDINATION.md logs/09R-P01-coordination-r2.md` checked at start and again
  before returning — identical both times.

### Coverage and evidence

All of the following is **inspection** of code at `a2884c8d` and of the decision text. No test, build or database
probe was run (nothing is implemented; the scratch databases were not used). An architecture-gate result accepts or
rejects the decision and its verification plan, not any execution.

- Requirements read: `01-room-membership-and-access.md` (all of 01A/01B and both focused-check paragraphs), README
  (design 1–9, delivery boundary, verification protocol), phases 02–04 in full and 05/06 by grep as consumers;
  root `AGENTS.md`, `src/AGENTS.md`, `src/adapters/persistence/AGENTS.md` (in full); learnings on access-rule sites,
  sibling sweeps, deferred FKs and grant anti-joins.
- Schema read (grep + ranges of `init_schema.sql`): `channel_principal_grants`, `channels`, `principals`,
  `membership_of`, `notification_principal_can_view`, `notification_recheck_channel_access`, `department_members`
  and its guards, `guard_department_principal_kind`, `department_principal_demoted`, `workflow_follow_reviewer_eligible`,
  `relay_desk_can_participate`, `department_administration_events` with its guards, `delete_company_tree`,
  `principals_company_user_fk`, key constraints on `principals` (`UNIQUE (company_id, id, kind)` confirms a demotion
  is a key update, so `FOR KEY SHARE` waits for it).
- Rust read: `Channel::participant_access` / `viewer_access` / `has_capability`; every production caller of those
  (grep); `authorize_channel` and `thread_access_for`; `IngressOrigin::internal_context`; `access_context_for_identity`;
  `channel_gate.rs`; `hold_channel_settings` / `verify_channel_settings` / `hold_principal_settings` / `commit_as_on`;
  `channel_edit.rs`; `channel.rs` insert, settings write, delete and allowlist grants; `department_desks.rs`
  (`prelock_ownership_on`, `rederive_on`, sync); `retire_member_on`; `remove_department_member_on`;
  `account_identity.rs` grant adoption; `authorize_target_on`; goal rollup `VISIBLE`; all Rust and SQL readers/writers
  of `channel_principal_grants` and all writers of `channels.settings_revision` (exhaustive grep).
- Assumptions challenged and the result:
  - *DB-side materialization under cascades/demotion/teardown* — sound by inspection: nested RI and AFTER triggers
    fire at the end of each inner statement; in `delete_company_tree` channels go first, so roster rows leave through
    the channel cascade, the revision bump finds no row, and the deferred consistency check sees no roster row at
    commit. A person principal structurally has a root membership (`principals_company_user_fk`), and every root
    removal path goes through demotion or the `users` cascade, so the root-membership FK carries liveness. Not
    executed.
  - *Lock order* — use-case writers (account → company → principal `KEY SHARE` → gate → channel row) and ingress
    (company `KEY SHARE` → gates shared → target/relay principals `SHARE` → rows) do not form a cycle; same-company
    retirements are serialized by the company lock. The gate is **not** part of the retirement path → F3.
  - *Kind-aware policy closes every surface* — read side reduces to the existing members-desk rule (one funnel,
    `require_readable_inbox`, 7 callers, plus direct `viewer_access` callers), so I accept it by inspection; the
    participation side has an unaddressed admitting branch → F1. SQL copies: 3 with the provenance clause (as the
    author lists) and 3 grant readers without one (`relay_desk_can_participate`, `agent_preparation.rs:105`,
    `channel_call_target.rs:521`) which need no change.
  - *Desk behavior unchanged* — not so for the settings revision of rooms on the generic edit → F2; desks themselves
    are unaffected by D1.4/D1.5 as written.
  - *Management/audit vs 06/08* — `management_role_on` / `authorize_target_on` are the right owners; person-only
    actors; system retirement writes no membership audit row, matching department membership. Label shape → F5.
  - *Deferrals* — binding/turn/discussion cancellation to p03 is what 01B.3 itself says ("mechanisms added in 03");
    09R-C001 r1 covers every deletion path. `channel.call` refusal is p05's item 5.x in the plan. Accepted.
  - *Base for 02–05* — roster PK supports composite FKs; see S2 for the agent-kind FK p03 will want.
- Reviewed only lightly: admin-wide views (Runs, Deliveries, attention, dashboard) — they follow existing desk rules
  and I did not trace what content each exposes; outbound delivery fan-out to thread principals; product-compose
  identity status (S3); `follow_reviewers::refresh_on` and `refresh_member_dependents_on` interplay with rooms.
- Mappings checked: TASK "Contract impact" (→ F6) and "D1 verification plan" (→ F1, F2, F3, F4). No evidence manifest
  applies to a gate round.

### Outcome

**Changes required** for decision revision r1. Actionable: 09R-P01-D1-F1 (high), F2, F3, F4 (medium), F5, F6 (low).
Optional: S1, S2, S3. Details and resolution history in `agent-review-findings.md`. Unresolved question for the
author: whether goal-rollup visibility through a room in a goal unit is intended (F6).

### Process and instruction feedback

- Gate size was right: schema, grant materialization, policy and lock order are one contract and were reviewable
  together in one pass. The gate was necessary — F1–F3 are all cheaper to fix before code exists.
- Useful in the author's record: line-anchored investigation and an explicit lock order. Missing: an inventory of
  code that admits *after* the policy predicate refuses (F1), and of side effects carried by a function being
  narrowed (F2). Candidates are recorded in those findings; both rest on one instance each, so no instruction change
  is supported yet.
- All six defects are defects in the gated decision or its verification plan; none is an implementation error.

## 09R-P01-D1-R2-N1 — correction recheck, gate 09R-P01-D1 r2

### Identity

- Date 2026-11-25; workflow `implement-opus-reviewed-2_4`; reviewer B = Fable 5.2 (same agent as R1). Phase p01, batch
  B1, stage: architecture-gate correction recheck, decision revision **r2** (TASK.md "Gate 09R-P01-D1 r2 — corrections
  to r1"; text as reviewed saved at `logs/09R-P01-D1-r2-decision-text.md`; r1 text unchanged against
  `logs/09R-P01-D1-r1-decision-text.md`).
- Worktree/branch as R1; HEAD `a2884c8d`; digest `ddad395efbd15dac08aa5ee32f51734bf09803aef19114f2d162386f98bad7f5`
  (same exclusions), unchanged. Coordination revision 3, 09R-C001 r2 proposed (supersedes r1), pinned copy
  `logs/09R-P01-coordination-r3.md` identical to the live file. Checked at start and before returning.

### Coverage and evidence (inspection only; nothing executed)

- Rechecked by finding ID: F1–F6, S1–S3; results are appended to each finding's resolution history.
- Code re-read for the corrections: `thread_principals_principal_fk` (`init_schema.sql:10280`) and the absence of any
  channel row lock in the inbound commit (grep of `src/adapters/persistence/thread`) for the F3 lock argument;
  callers of `write_channel_settings_on` for F2; plan 05B.3 for the outbound-recipient assignment in F1/F3;
  anchors cited in F6.
- r1 decisions affected and rechecked: D1.4/D1.7 (revision bump), D1.5 (fallback), D1.6/D1.7 (retirement window),
  D1.8 (label), D1.2 (S1/S2 columns and index). Other r1 decisions reuse the R1 review.
- Not verified: S3's expectation about an unverified account's identity status (r2 defers it to a pinning test);
  whether existing desk tests assert a single revision step per edit (F2 observation).

### Outcome

**PASS** for decision revision 09R-P01-D1 r2. No new findings. F1–F6 resolved at decision level; their implementation
and the planned checks are to be reviewed in the B1 batch review. 09R-C001 r2 is consistent with the decision.

### Process and instruction feedback

- One correction round sufficed; the author addressed every finding in one revision. No instruction change supported.

## 09R-P01-B1-R1-N1 — batch review of B1 (01A + 01B), implementation

### Identity

- Date 2026-11-25; workflow `implement-opus-reviewed-2_4`; reviewer B = Fable 5.2 (same agent as the gate rounds).
  Phase p01, batch B1, stage: batch review. Gated decisions: 09R-P01-D1 r1 + r2 (passed `09R-P01-D1-R2-N1`), plus the
  author's proposed amendment "F2 as built" reviewed here as **D1 r3**.
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`; phase start = review base = HEAD
  `a2884c8d`; the batch is the working tree (29 modified files, 3 new `room*.rs`). Digest
  `86a52bec8747eb514838c8974c5bf3f51be1cbaafcaf5d345ad52ecf4b087868` (same exclusions), confirmed at start and before
  returning.
- Coordination revision 4 (09R-C001 r2 active, target p03). The assignment cited the r3 pin; r4 differs from it only
  in state lines and the revision log, and I pinned the file as reviewed at `logs/09R-P01-coordination-r4.md`
  (identical to the live file before returning). p01 does not contradict 09R-C001 r2: roster deletion on every path
  revokes grants in the database, and p01 adds no binding/turn behavior.

### Coverage and evidence

- **Read in full:** the schema diff; `room.rs`; diffs of `channel.rs`, `channel_edit.rs`, `department_desks.rs`,
  `department/audit.rs`, `department.rs`, `goal_rollup.rs`, `association.rs`, domain `channel.rs` / `participant.rs` /
  `department.rs`, ports and `use_cases/channel.rs`, `ingest/routing.rs`, the history page; `room_competing_tests.rs`;
  the authorization, matrix, ingest, deferred-trigger, retirement and goal tests in `room_tests.rs`.
- **Read lightly:** the schema-guard, limits and management/audit tests (assertion lines only); fixture-only edits
  (`kind: Default::default()` literals, test doubles); fmt/clippy/SQLx/stack logs (results taken from the author's
  logs, not rerun).
- **Executed by me on the reviewed digest** (test DB `openbot_p09p01_mac02_test`, dev DB `openbot_p09p01_mac02`):
  - `cargo test --locked --offline --lib -- tests::rooms:: channel::tests::room_ <three revision-step tests>
    access_mode_unverified_account department_schema_grant_provenance follow_ goal_ thread_party party` →
    213 passed, 0 failed, 2 ignored; all 27 room tests among them. Log `logs/b1-r1-reviewer-focused-run1.txt`.
  - The author's affected-family filter (`access_mode department desk channel notification thread schema association
    follow goal_ unit_archive delegated root_ company_invite team pages:: participant identity relay`) →
    1884 passed, 1 failed, 12 ignored. Log `logs/b1-r1-reviewer-affected-run1.txt`. This closes the author's stated
    gap that their affected run predated the F2 narrowing.
  - The one failure, `doop_agent_current_preparation_reaches_ready_before_model_io` (`left: 9, right: 7`), is
    unrelated: the test pins prepared version 7, `PREPARED_AGENT_VERSION` is 9 at `src/application/workflow/agent.rs:29`,
    and no agent-history or `workflow/agent.rs` file is in this diff.
  - `check-evidence.py … --expect-artifact 86a52bec…` → valid (5 PASS, 2 FAIL retained, 1 NOT EXERCISED: full suite).
- **Decisions asked of me:**
  1. *F2 narrowed to `+ CASE WHEN kind='room' THEN 1 ELSE 0 END`* — **accepted as D1 r3.** A desk edit still moves
     its revision once through `rederive_on`, a room edit once in `write_channel_settings_on` (its only caller is
     `channel_edit.rs`); "moved on by every settings edit" holds for both kinds, and the three existing one-step
     assertions were kept rather than weakened. Asserted by `room_management_generic_edits_cannot_open_a_room`
     (`before + 1`) and `room_membership_competing_settings_edit_supersedes_inbound`.
  2. *`workflow_follow_reviewer_eligible` calls `notification_principal_can_view`* — **accepted.** The removed inline
     clause and the called function agree: public mode or a view grant under the same provenance/verification rule;
     the owner case is already covered by the outer `tenant.user_id` clause, and grants cascade with the channel, so
     the dropped `LEFT JOIN` changes nothing. It removes one SQL copy. The existing `follow` tests pass on it; the
     missing room-side assertion is in F1.
  3. *S3 as built* — **accepted.** A member with an unverified email posts because their account identity row is
     `verified`; what a room refuses is an observed identity on a member's principal, which is what D1.5 set out to
     refuse and what 01B.1 requires (company membership plus a room grant). The gate's expectation was wrong, not the
     code; the test pins both halves.
- **Gate findings rechecked against the code:** D1-F1 fallback desk-only, with the room refusal and the desk
  regression driven through real ingest; D1-F2 as above; D1-F3 retirement-vs-inbound and add-vs-demotion on real
  connections; D1-F5 `channel_label jsonb` via `department_audit_label`, delete audited before the `DELETE`; D1-F6
  `VISIBLE` desks only, with a decisive test; S1/S2 columns and index present.
- **Not exercised:** the full database-backed suite (plan's final gate); binding/turn/discussion cancellation and the
  turn-admission race (09R-C001, p03); the items in F1.

### Outcome

**Changes required**, narrowly: one low actionable finding, `09R-P01-B1-R1-F1` (verification coverage narrower than
the gated plan and not recorded as such). One optional suggestion, `09R-P01-B1-R1-S1`. No defect found in the
production code or schema. The three decisions asked of me are accepted.

### Process and instruction feedback

- Batch size was reviewable in one pass; the gate paid off (no architectural finding at batch review).
- Useful: the author's explicit "as built" sections for deviations, and retained failing logs.
- Candidate (workflow, scope: author's verification mapping): "when the built checks differ from the gate's planned
  checks, list each dropped or reduced check with a disposition, as deviations in code are listed." Evidence: F1.
  One instance; no change supported yet.

## 09R-P01-B1-R2-N1 — correction recheck of B1 for 09R-P01-B1-R1-F1 (and S1)

### Identity

- Date 2026-11-25; workflow `implement-opus-reviewed-2_4`; reviewer B = Fable 5.2 (same agent). Phase p01, batch B1,
  stage: batch correction recheck. Base = HEAD `a2884c8d`, batch = working tree; digest
  `9de20481aebb23d6d94dc00f17275d50a9fa6d9cf2d706c078f6d3eccdcaca6e` (same exclusions), confirmed at start and before
  returning. Coordination revision 5 (adds 09R-C002 r1, active, target p03; 09R-C001 r2 unchanged), live file
  identical to `logs/09R-P01-coordination-r5.md`. Gated decisions D1 r1 + r2 + r3 (F2 narrowing, accepted in B1-R1).

### Coverage and evidence

- Delta checked: files newer than my R1 logs are `room_tests.rs` and the init schema (plus `src/lib.rs`/`src/main.rs`
  with no content change against `a2884c8d`); the schema delta against R1 is the demotion-trigger comment only
  (read). I had no stored copy of the R1 `room_tests.rs`, so the test delta was checked by reading the two named
  tests, not by diff.
- Read: the 20-case matrix (new `department_membership` row through `DepartmentUseCases::add_member`, admin person)
  and the `readable_thread` assertions; TASK "B1 correction for 09R-P01-B1-R1"; notice 09R-C002 r1.
- Executed by me on this digest (recreated scratch DBs): `cargo test --locked --offline --lib -- tests::rooms::
  channel::tests::room_ <three revision-step tests>` → 30 passed, 0 failed (`logs/b1-r2-reviewer-room-run1.txt`).
- Inspected, not rerun: the author's follow run (115 passed), fmt, clippy, SQLx check. `check-evidence.py` validates
  the R2 manifest against the digest (6 PASS, 1 retained FAIL from the stale-DB run, 1 NOT EXERCISED).
- Reused from B1-R1: the whole production-code review and my affected-family run (1884 passed, one unrelated
  failure); the delta contains no production code change.
- Still not exercised: full database-backed suite (plan final gate); room-run reviewer eligibility,
  `inspectable_runs` on a room, removal racing a room notice (09R-C002 r1, p03); binding/turn cancellation (09R-C001 r2).

### Outcome

**PASS** for batch B1 at digest `9de20481aebb23d6d94dc00f17275d50a9fa6d9cf2d706c078f6d3eccdcaca6e`. `09R-P01-B1-R1-F1`
resolved (cases added where p01 can build them; the rest recorded NOT EXERCISED with an owning notice); S1 adopted.
No new findings.

### Process and instruction feedback

- One correction round; the author used a coordination notice for the deferred checks, which makes the gap visible
  to p03. No instruction change supported.
