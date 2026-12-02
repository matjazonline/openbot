# Reviewer notes — 10B-P02

## 10B-P02-D1-R1 — architecture gate, decision `10B-P02-D1` r1 (2026-11-28)

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md), review [REVIEW.md](REVIEW.md); batch B1
  (02A–02D); stage architecture gate; gated decision `10B-P02-D1` r1 (D1.1–D1.11).
- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. No subagents.
- Phase `10B-P02`; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`; HEAD
  `964626c3`; snapshot digest `d1496ddcb7babdd8e303160e981c44776562e3b5a2a815469f951df8d20153d3` (exclusion
  `plan/10-blueprints/phases/p02/docs`), recomputed by me at the start: equal. It contains the accepted p01 files
  (`398eb855…` under p01's exclusion) and no p02 code.
- Coordination `plan/10-blueprints/COORDINATION.md` revision 4, notice `10B-C001` r2 (p02 acknowledged). Inputs:
  [logs/10B-P02-D1-R1-inputs.sha256](logs/10B-P02-D1-R1-inputs.sha256).

### Coverage and evidence

Requirements used: `02-plan-and-diff.md` in full, README, 03 (03B, 03C), 05 (05A, 05B), the notice, the AGENTS.md
files read for p01 plus `src/application/AGENTS.md`. Inspection only; a pass would accept the verification plan,
not its execution.

Code read for this gate: `create_department_with_id_on` (`department/lifecycle.rs:31-103`); `roles.rs` in full
(assign, clear, sponsor rules, single-holder replace); `write_placement_on` (`department.rs:449-499`);
`unit_reaches` and `agent_reaches` (`init_schema.sql:16052-16086`); `check_agent_reach_on` and
`check_agent_model_reach_on` (`unit_resources.rs:339-436`); `resolve_model_on` and `ready_models_on`; the p01
adapter's limits.

Not read, so the decisions resting on them are unverified by me: `current_source` in the agent authoring choices
(the MCP availability rule of D1.2), `managed_units` (`persistence/administration.rs`), the room commands, the
archive and restore writes, `follow_department_lead_on`.

The author's challenge list:
- **Ref model for new entities.** Sound: a `New(slug)` that is taken by apply time re-plans to a conflict or an
  `Existing`, so the digest moves. No finding.
- **Lead on create versus later `AssignRole`.** Matches the code: create assigns the lead before provisioning the
  desk; an agent the plan creates needs its unit first. Equality with the product is p03's test. No finding, but
  see F3 for lead replacement.
- **Archived-unit rule.** Restricting an archived unit to its restore is reasonable (its subtree is not read);
  one gap, F4.
- **Reach from resulting placements.** Right for skills and MCP; wrong omission for models, F2; S1.1.
- **Digest.** Serves p03's stale check (a stated-and-equal field changed later yields a new operation) and p05's
  approval (the frozen arguments carry it). S1.2.
- **Preview view.** Matches 02D.3; no finding.
- **Missing requirements.** The read scope, F1, is the main one.

### Outcome

**Changes required** for `10B-P02-D1` r1. Actionable: `10B-P02-D1-R1-F1` (medium to high), `-F2` (medium), `-F3`
(medium), `-F4` (low). Optional: `10B-P02-D1-R1-S1`. Details in
[agent-review-findings.md](agent-review-findings.md). Freshness at return: HEAD `964626c3`; TASK.md,
COORDINATION.md and `02-plan-and-diff.md` digests equal the saved inputs.

### Process and instruction feedback

- The gate was warranted and the right size. The author's list of things to challenge pointed at the right
  places; three of the four findings came from reading the owner functions those items name one branch further
  than the gate did.
- Candidate instruction (scope: architecture gates that compose existing writes): for each operation, cite the
  owner function's preconditions and side effects, not only its name. Evidence: F2, F3. One phase.

## 10B-P02-D1-R2 — architecture-gate recheck, decision `10B-P02-D1` r2 (2026-11-28)

### Identity

- Workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "Gate 10B-P02-D1 r2 — changes from r1"; batch
  B1; stage correction recheck of the gate; follows `10B-P02-D1-R1`.
- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. No subagents.
- Phase `10B-P02`, same worktree and branch; HEAD `964626c3`; snapshot digest
  `d1496ddcb7babdd8e303160e981c44776562e3b5a2a815469f951df8d20153d3` recomputed: equal. No p02 code.
- Coordination revision 4, notice `10B-C001` r2 unchanged. Inputs verified against
  [logs/10B-P02-D1-R2-inputs.sha256](logs/10B-P02-D1-R2-inputs.sha256) (the author's file; all three OK).

### Coverage and evidence

- Rechecked each R1 finding against the r2 text. Code read for this round: `restore_department_on`
  (`department/archive.rs:360-404`), `unit_default_model` (schema 16227-16244), the create path's call of
  `resolve_model_on` (`company_agent.rs:125-150`); the sponsor order was walked by hand against `clear_sponsor_on`
  and `assign_sponsor_on` (read in R1) for five cases.
- The three points the author asked to have challenged: dropping `ClearRole.successor` — sound for a fully stated
  set, F2 for a partly stated one; archived unit with `archived: true` as no operation with `skipped` outside the
  digest — sound; reach checked at each operation's point and against the final reach — sound and matches where
  the owners check.
- Still unverified by me: `agent_authoring/choices.rs` (the save-time `agent_reaches` check and MCP availability),
  `managed_units`, the room commands, `archive_department_on`, `follow_department_lead_on`.
- Inspection only.

### Outcome

**Changes required** for r2: `10B-P02-D1-R2-F1` (low) and `10B-P02-D1-R2-F2` (low). R1-F1 to F4 fixed as decisions,
R1-S1 taken; details in [agent-review-findings.md](agent-review-findings.md). Both remainders are narrow and need
a sentence and a test each. Freshness at return: HEAD, snapshot digest and the three inputs unchanged.

### Process and instruction feedback

- The r2 format (each item naming the r1 text it replaces, with the owner lines re-read) made the recheck direct.
  No instruction change supported.

## 10B-P02-D1-R3 — architecture-gate recheck, decision `10B-P02-D1` r3 (2026-11-28)

### Identity

- Workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "Gate 10B-P02-D1 r3 — changes from r2"; batch
  B1; stage correction recheck of the gate; follows `10B-P02-D1-R2`.
- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. No subagents.
- Phase `10B-P02`, same worktree and branch; HEAD `964626c3`; snapshot digest
  `d1496ddcb7babdd8e303160e981c44776562e3b5a2a815469f951df8d20153d3` recomputed: equal. No p02 code.
- Coordination revision 4, notice `10B-C001` r2 unchanged. Inputs verified against the author's
  [logs/10B-P02-D1-R3-inputs.sha256](logs/10B-P02-D1-R3-inputs.sha256): TASK.md `e3f2c655…7bf2869`, COORDINATION.md
  and `02-plan-and-diff.md` unchanged.

### Coverage and evidence

- Rechecked `10B-P02-D1-R2-F1` and `-F2` against r3.1 and r3.2; walked the four tabled sponsor cases against
  `assign_sponsor_on` and `clear_sponsor_on` (read in R1). No new code read. r1 and r2 text not changed by r3
  reuses the inspection of rounds R1 and R2 (HEAD unchanged).
- Still unverified by me, as in R2: `agent_authoring/choices.rs`, `managed_units`, the room commands,
  `archive_department_on`, `follow_department_lead_on`. Inspection only; this pass accepts the decisions and the
  verification plan, not any test result.

### Outcome

**PASS for decision revision `10B-P02-D1` r3** (snapshot digest `d1496ddc…0153d3` on `964626c3`). No open
actionable finding from rounds R1–R3. One optional suggestion, `10B-P02-D1-R3-S1`. Resolution entries in
[agent-review-findings.md](agent-review-findings.md). Freshness at return: HEAD, snapshot digest and the three
inputs unchanged.

To check at the batch review, from this gate: the plan read never touching an unstated list (and never the
root's people); the refusal instead of a cut list; model reach and the `default` comparison; the sponsor order
with no successor; `skipped` and `permitted` outside the digest; the R3-S1 case; and the unverified owner
functions above against the operations that call them.

### Process and instruction feedback

- Three rounds again, each narrower than the last; rounds 2 and 3 were remainders of round 1's findings rather
  than new areas. The R1 candidate instruction (cite each owner's preconditions and side effects) stands; no
  further change supported.

## `10B-P02-B1-R1` — batch review, plan and diff, 02A–02D (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run (medium requested; not controllable).
  The review was interrupted once by context compaction and once by a usage limit and resumed on the same
  artifact; digest re-verified at each resume.
- Artifact: digest `6d337a91b6710e1a53821edd237751a65c3377de5a4c489fcc1f45ab5b8f354a` on `964626c3`, excluding the p02 docs dir; recomputed with `scripts/snapshot.sh` at
  start, at resume and at return. Inputs: [logs/10B-P02-B1-R1-inputs.sha256](logs/10B-P02-B1-R1-inputs.sha256).
- Requirements derived from: `plan/10-blueprints/README.md`, `02-*.md` (02A–02D), COORDINATION.md (notice
  `10B-C001`), root AGENTS.md, TASK.md gate r1–r3 and refinements 1–7.

### Coverage

- Read in full: `plan/mod.rs`, `plan/units.rs`, `plan/roles.rs`, `plan/channels.rs`, `plan/agents.rs`,
  `preview.rs`, `blueprint/mod.rs` (`preview` use case), `adapters/persistence/blueprint_plan.rs`, the scoped
  read helpers of `adapters/persistence/blueprint.rs` (`roles`, `members`, `agents`, `skills`, `channels`,
  `plan_inputs`), the route diff in `routes/department.rs`.
- Read in part: `operation.rs` (types and serde names, not every line); `ports/blueprint.rs` (plan types and
  `BindingRecord`); `plan_tests.rs` (all 28 names, bodies of the refusal-bound, operation-bound cases);
  `blueprint_plan_tests.rs` (the stated-lists/archived case in full, the other two by name);
  `blueprint_route_tests.rs` (names and assertions of the plan case only).
- **Not covered thoroughly, said rather than passed:** most test bodies in `plan_tests.rs` were not read line by
  line for vacuous assertions; `canonical.rs::digest_of` was not re-read this round (p01-accepted code, called
  with the `{format_version, document_digest, target, operations}` value seen in `plan/mod.rs`);
  `managed_units` and `agent_authoring` choices were not read (the path named in the adapter comment,
  `agent_authoring/choices.rs`, does not exist under `src/application`; the availability rule was checked against
  the schema instead: `enabled`, `deleted_at`, `unit_id`, operation and grant `revoked_at`, PK
  `(company, connection, name)` so one version per operation).

### Checks

- Tenant scope: every query in `blueprint_plan.rs` has `company_id = $1` in each table predicate and join;
  `unit_default_model($1, …)` takes the company. One `REPEATABLE READ, READ ONLY` transaction.
- `require_management(Unit(target))` runs before parse and before any plan read; `managed_units` is read after the
  snapshot and feeds only `permitted`, which is outside the digest. Route: `DefaultBodyLimit` at
  `MAX_DOCUMENT_BYTES`, YAML by `Content-Type`, JSON otherwise.
- Lists read only when stated; a root's members never (`unit_rows`); member, role-holder, placement and roster
  bounds refuse with `blueprint.too_large`. Agents, skills and channels do not: F3.
- Default model: `default_models` is chain-resolved per unit by `unit_default_model`, so the planner stopping at
  the first existing unit of the chain is right; a default lies on the creation unit's own chain, so reach holds.
- Refinements: 1 accepted (closes `10B-P02-D1-R3-S1`); 2 accepted (`removable` at all four list kinds; an
  unaddressed old decider is demoted by the owner, never cleared); 3, 4, 5 accepted as read; 6 accepted (export
  ignores the new fields; note for p03 that a `Kept` tool is identified by its binding row id, which must survive
  a binding rewrite or an applied plan will not re-plan empty); 7 accepted for MCP and skills, incomplete for
  HTTP bindings and the model: F2.
- Evidence: `check-evidence.py logs/10B-P02-B1-R1.evidence.json --expect-artifact <digest>`: valid, 5 PASS. Author
  logs read: 59 tests pass; stack budget run at 2,048 KiB passes for the family; fmt log empty; clippy has 11
  warnings, all in files outside this batch (`attribution/mod.rs`, knowledge and run-scope tests).
- Reviewer run: `cargo +1.95.0 test --locked --offline --lib -- blueprint_`: 59 passed, 0 failed
  ([logs/10B-P02-B1-R1-reviewer-tests.txt](logs/10B-P02-B1-R1-reviewer-tests.txt)). No load test run (shared
  Postgres). Full suite not run (final gate, p07).
- Author's "Not exercised" items (agent actor; the axum body-limit layer; >2,000 reviewers/sponsors through the
  database; a roster over 64; `MAX_PLAN_AGENT_ROWS`): accepted as stated except that the cut in F3 is a sixth
  unexercised bound that is not listed.

### Outcome

**Changes requested** at digest `6d337a91b6710e1a53821edd237751a65c3377de5a4c489fcc1f45ab5b8f354a`. Actionable: `10B-P02-B1-R1-F1` (medium), `-F2`, `-F3`, `-F4` (low).
Optional: `-S1`, `-S2`. Findings in [agent-review-findings.md](agent-review-findings.md). Freshness at return:
HEAD and digest unchanged.

### Process and instruction feedback

- F1 is a requirement stated in a coordination notice and restated in the gate with no row in the verification
  mapping; a mapping row per notice item would have caught it before review.

## `10B-P02-B1-R2` — batch recheck of F1–F4 (2026-11-29)

- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. Artifact digest `dcbd7a1db891eac4dc4897d05bf0e3c2b96660145d0c4df6e9dd7cf5702192cc` on `964626c3`,
  recomputed at start and at return. Inputs: [logs/10B-P02-B1-R2-inputs.sha256](logs/10B-P02-B1-R2-inputs.sha256).
- Scope: the four findings by ID and the code they changed (`plan/channels.rs::desk`, `plan/mod.rs::stated_addresses`,
  `plan/units.rs::new_unit` and the `desks` loop, `plan/agents.rs::{tools, connection_unit, kept_tool,
  unstated_resources}` and its call site, `blueprint.rs` bindings query, `blueprint_plan.rs::within` and its
  three uses), plus the two larger new tests in full. Not re-read: unchanged planner code, `export_tests.rs`
  fixtures, the database test's new assertion (taken from the passing run and the author's description).
- Evidence: manifest `logs/10B-P02-B1-R2.evidence.json` valid for the digest, 5 PASS. Reviewer run of
  `cargo +1.95.0 test --locked --offline --lib -- blueprint_`: 63 passed, 0 failed
  ([log](logs/10B-P02-B1-R2-reviewer-tests.txt)). Author clippy log: the same baseline warnings, none in blueprint
  files. Full suite not run (final gate).
- Observation, not a finding: an unedited export of an agent whose HTTP connection is disabled now re-plans to
  `blueprint.unknown_reference` when `tools` is stated, the same rule refinement 7 set for MCP.

### Outcome

**PASS for batch B1 at digest `dcbd7a1db891eac4dc4897d05bf0e3c2b96660145d0c4df6e9dd7cf5702192cc`.** `10B-P02-B1-R1-F1`…`-F4` fixed; `-S1`, `-S2` deferred to p03 as
recorded. No new findings. Freshness at return: HEAD and digest unchanged.
