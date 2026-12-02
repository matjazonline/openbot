# Reviewer notes — phase 10B-P03 (Apply)

## `10B-P03-D1-R1` — architecture gate, decision `10B-P03-D1` r1 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run (medium not controllable).
- Inputs verified against [logs/10B-P03-D1-R1-inputs.sha256](logs/10B-P03-D1-R1-inputs.sha256) (4 OK): TASK.md
  `4016905d3eb5237dcb5a9455cbc0644154b86d2a7a65d2dcbcd641b585120d34`, `03-apply.md`, README.md, COORDINATION.md r5. HEAD `964626c3`; snapshot digest excluding the p03 docs
  `3bddce0b1839ee59442e93385cc3cb6632c9fe4467dcacd788aa77a84b29fcfd`. No p03 code exists; this is inspection of the decision against the existing owners.
- Requirements derived from `03-apply.md` (03A–03E, focused checks), notices `10B-C001` r2 and `10B-C002` r1,
  root AGENTS.md.

### Facts of the trace checked against code

- Lock prefix: `begin_department_write` (`department.rs:229`) = `start` (timeouts, actor `users FOR SHARE`) then
  `lock_team` (`companies FOR NO KEY UPDATE`, actor principal and root membership `FOR UPDATE`). **Confirmed.**
  Re-taking these in one transaction is a no-op; owners that take `FOR SHARE` on rows held `FOR UPDATE` are
  fine. Locks taken inside a rolled-back savepoint are released, which is harmless here.
- Writers and the company lock: **confirmed for the owners apply calls and for MCP, model, HTTP and move
  writes; not true for person address renames** (F4). Skill insert/update are single statements with no lock
  (confirmed, `skill.rs:150,489`); skill move takes the company lock first, so company → skill row is the one
  order and the pre-lock cannot deadlock with it.
- `operation_id`: `audit::record_on` (`department/audit.rs:101-104`) uses the transaction-local setting or sets
  a random one. **Confirmed.** `set_config(…, true)` is reverted by `ROLLBACK TO SAVEPOINT` (Postgres GUC
  semantics; not run). UNIQUE `(company_id, operation_id, principal_id, department_id, role)`
  (`init_schema.sql:18121`): NULL roles are distinct; sponsor demotion writes no event (`roles.rs:128-140`); a
  lead replacement writes cleared(old) and assigned(new). I found no plan that writes one (principal, unit,
  role) twice. **Argument accepted**, with the caveat that it rests on the planner never clearing and
  re-assigning one holder.
- Authority placement: create/update/archive/restore/members in the caller (`department.rs:603-680`), roles
  inside (`department/root.rs:4`), budgets inside (`unit_budgets.rs:43`), channel edit inside
  (`channel_edit.rs:117-135`). **Confirmed**; update's rule is the parent's manager, which the plan mis-marks (F1).
- Binding ids: **confirmed, conditionally** (`choices.rs:17-36`; S3).
- Own transactions: agent save (`agent_authoring/mod.rs:40`, `begin_authorized`, 5 s `bounded`) and rooms
  (`room.rs:40`, `begin_room_write`). **Confirmed.**

### Gated decisions

- Schema (D1.1): accepted. Follows the events table; no FK to units; agent columns tied to origin; 1 MiB summary
  holds 4,096 entries. No finding.
- Lock order, skill pre-lock, savepoint + `set_config`, replay under the company lock (fingerprint includes
  actor, target and both digests): accepted, subject to F2 (time and waiters) and F4 (the fact).
- Extraction list (D1.4): accepted for departments, skills, channels, rooms and agent save-and-publish;
  incomplete for agent creation (F3).
- Spam policy in the command: accepted (application configuration; the adapter cannot read it).
- Empty-plan record: accepted as a decision; to be recorded as a correction (F5).

### Not covered

- `archive_department_on`, `restore_department_on`, `follow_lead_on`, `provision_department_desk_on`,
  `ChannelPersistence::create`, `create_room`/`change_room_roster` bodies, `publish_agent`, and
  `workflow_provisioning_commands` replay were not read; the room and channel rows of the trace are taken from
  the author. Member retirement and invite acceptance were not traced for the lock claim. p05's action
  transaction prefix was not read. Nothing was executed.

### Outcome

**Changes requested for `10B-P03-D1` r1.** Actionable: `10B-P03-D1-R1-F1`, `-F2` (medium), `-F3`, `-F4`,
`-F5` (low). Optional: `-S1`, `-S2`, `-S3`. Findings in [agent-review-findings.md](agent-review-findings.md).
Freshness at return: inputs and HEAD unchanged.

### Process and instruction feedback

- F1 is an owner fact I did not trace at the p02 gate (the plan's authority marks were reviewed against the 03C
  table, not the functions). Candidate instruction: a gate that annotates authority must cite the owner's check
  line per operation kind.

## `10B-P03-D1-R2` — recheck, decision `10B-P03-D1` r2 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Inputs verified against
  [logs/10B-P03-D1-R2-inputs.sha256](logs/10B-P03-D1-R2-inputs.sha256) (4 OK); TASK.md `7a01a25a1d2ebca57fdf221e16c4fa5d38d405a79a1722066755fdbb37661119`; HEAD `964626c3`.
- Rechecked the five findings and three suggestions by ID against r2.1–r2.6. New code read for this round:
  `company_agent.rs:20-168, 306-376` (the shared creation, its authority and the product caller). Owner facts for
  r2.1 reuse the reading of round R1 (`department/root.rs`, `department.rs:73-99`). r1 text not changed by r2
  reuses R1's inspection.
- To check at the batch review: the planner edit and every digest-bearing test it moves; that the deadline check
  and the bound re-assertion sit at the `apply_step` seam for every step kind; `blueprint.busy` only for the
  prefix; the operation-id setting cleared on success and reverted on failure; the "not covered" owners of R1
  (archive, restore, channel create, rooms, publish) as apply calls them.
- Still not exercised by decision: the person-rename race.

### Outcome

**PASS for decision revision `10B-P03-D1` r2.** No open finding from rounds R1–R2. Freshness at return: inputs
and HEAD unchanged.

## `10B-P03-B1-R1-N1` — batch review, plan and diff, 03A–03E (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Artifact digest `feb08398d60e7c2fd4dfa3b943cb6e6a5cb3dc3c29921f4d59a4becc35bba46f` on `964626c3`,
  recomputed with `scripts/snapshot.sh plan/10-blueprints/phases/p03/docs` at start and at return. Inputs:
  [logs/10B-P03-B1-R1-inputs.sha256](logs/10B-P03-B1-R1-inputs.sha256).

### Coverage

- Read in full: `src/adapters/persistence/blueprint_apply.rs` (all 1,183 lines); the HEAD diffs of
  `department.rs`, `skill.rs`, `channel.rs`, `room.rs`, `agent_authoring/mod.rs`, `agent_publication/mod.rs`,
  `company_level_authority.rs` and the migration; the apply route and `apply_refusal`; the `apply` use case.
- Read in part: `blueprint_apply_tests.rs` (all names; the late-refusal and permitted-matches tests in full);
  `use_cases/channel.rs` and `use_cases/department.rs` validations; `use_cases/skill.rs` create/update.
- **Not covered thoroughly, said rather than passed:** the planner edit (`plan/mod.rs`, `plan/units.rs`,
  `plan/roles.rs`, `preview.rs`, `operation.rs`) was not re-read line by line; I rely on r2.1, the passing
  digest and authorization tests, and the permitted-matches test. The other thirteen apply tests, the route test
  and the port types were not read line by line. `archive_department_on`, `restore_department_on`,
  `commands::publish_on` and `storage::active_on` bodies were not read (the extractions call them unchanged).
  `infra` wiring was not read. The 1,408-test owner run is the author's; I did not repeat it (719 s).

### Own items from D1-R2

- Deadline check and bound re-assertion: both at the top of the loop in `run_on`, before every step, for every
  kind. **Confirmed.**
- Busy only for the prefix: the prefix's own mapping is reused (refinement 1); a lock timeout inside a step can
  also surface as a `Conflict` operation refusal (S1).
- Operation id: set inside the savepoint, reverted by its rollback on refusal or error, cleared with `''` after
  the savepoint commits. **Confirmed.**
- Extractions leave the product path unchanged: department (six), channel create, room create/roster, agent
  save, statement bounds — each is the old body moved, with the same order of checks and writes; the skill trait
  methods are untouched and the new `_on` adds the recheck for apply only. **Confirmed by diff.**
- Schema: columns, checks, PK, UNIQUE, origin/agent-column CHECK and the immutability trigger match D1.1.

### Refinements

1. Busy reuses the prefix's 409: accepted (no machine code; a client tells it from stale by the absent `code`).
2. No origin field yet: accepted; the row hardcodes `'person'`, p05 adds the rest.
3. Whole writes from the stored row: accepted; `assignments` names the previous binding on equal alias and
   choice, as `choices::resolve` needs.
4. "Validations are the owners'": incomplete for channels (F1).
5. Step-refusal codes at the route: accepted.

### Evidence

- `check-evidence.py logs/10B-P03-B1-R1.evidence.json --expect-artifact <digest>`: valid, 7 PASS.
- Reviewer run of `cargo +1.95.0 test --locked --offline --lib -- blueprint_`: 78 passed, 0 failed
  ([log](logs/10B-P03-B1-R1-reviewer-tests.txt)). Author logs read: owner families 1,408 passed / 10 ignored;
  stack budget at 2 MiB passes; clippy shows the baseline warnings only. Full suite not run (final gate, p07).

### Outcome

**Changes requested** at digest `feb08398d60e7c2fd4dfa3b943cb6e6a5cb3dc3c29921f4d59a4becc35bba46f`. Actionable: `10B-P03-B1-F1` (medium), `-F2`, `-F3`, `-F4` (low).
Optional: `-S1`, `-S2`. Freshness at return: HEAD and digest unchanged.

### Process and instruction feedback

- F1 is the same class as p02's own-desk finding: a rule that lives in a use case is lost when a new caller
  enters at the persistence owner. Candidate instruction for extraction work: list, per owner, the validations
  that sit above the extracted function and where the new caller gets each.

## `10B-P03-B1-R2-N1` — batch recheck of F1–F4, S1, S2 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Artifact digest `c8d3fadf1952bb1266f7807551640db20bda3e57fbe1721f88bca4406c267ca5` on `964626c3`,
  recomputed at start and at return. Inputs: [logs/10B-P03-B1-R2-inputs.sha256](logs/10B-P03-B1-R2-inputs.sha256).
- Read for this round: `blueprint_apply/channels.rs` (interlock, creates, `update_on`, `channel_on`),
  `blueprint_apply/mod.rs` (`apply`, `apply_on`, `run_on`, `apply_step`), the diff of
  `company_level_authority.rs`, and the two new competing tests in full. **Not re-read:** the moved bodies in
  `units.rs`, `skills.rs`, `agents.rs`, `record.rs` (the author states they moved unchanged; the 81 tests pass
  over them), the widened permitted-matches test body, and the moved competing tests.
- Evidence: manifest `logs/10B-P03-B1-R2.evidence.json` valid for the digest, 7 PASS. Reviewer run of
  `cargo +1.95.0 test --locked --offline --lib -- blueprint_`: 81 passed, 0 failed
  ([log](logs/10B-P03-B1-R2-reviewer-tests.txt)). Owner-family and stack-budget results are the author's.
  Full suite not run (final gate, p07).
- For p05: `apply_on` takes `locked_at` from its caller; the busy answer is recognised by message equality with
  one constant.

### Outcome

**PASS for batch B1 at digest `c8d3fadf1952bb1266f7807551640db20bda3e57fbe1721f88bca4406c267ca5`.** `10B-P03-B1-F1`…`-F4` fixed; `-S1`, `-S2` taken. No new findings.
Freshness at return: HEAD and digest unchanged.
