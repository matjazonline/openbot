# Reviewer notes — 10B-P01

## 10B-P01-D1-R1 — architecture gate, decision `10B-P01-D1` r1 (2026-11-28)

### Identity

- Workflow `implement-opus-reviewed-2_4`; task [TASK.md](TASK.md), review [REVIEW.md](REVIEW.md); batch B1
  (01A–01D); stage architecture gate; gated decision `10B-P01-D1` r1 (D1.1–D1.10).
- Reviewer B: Fable 5.2 (`claude-fable-5-2`), run at low reasoning effort (the workflow names Fable/medium; the
  effort actually applied to this round was low). No subagents.
- Phase `10B-P01`; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`; phase start,
  review base and HEAD all `964626c3`. No artifact digest: no code exists. `git status` at start and at return:
  only `plan/10-blueprints/README.md` (modified), `COORDINATION.md` and `phases/` (untracked).
- Coordination: `plan/10-blueprints/COORDINATION.md` revision 1, no notices. Its plan-wide instructions agree with
  the README decisions of 2026-11-28 (design 1–10 adopted; proposals 1, 2, 4, 5 confirmed; 3 declined; 07–09
  fields in scope from p01).
- Input identities (sha256, saved in [logs/10B-P01-D1-R1-inputs.sha256](logs/10B-P01-D1-R1-inputs.sha256)):
  TASK.md `c3a072ff…c9c485`, COORDINATION.md `6c15d00d…fdb586c`, README.md `3d24cb69…fc98c`. Freshness: rechecked
  before returning; see the outcome.

### Coverage and evidence

Requirements read in full: README, 01 through 05, root/`src`/`http`/`persistence` AGENTS.md, the skill sections
and three references. Everything below is inspection of code and schema; no test was run (none exists for a gate),
and the pass or fail of the verification plan's future tests is not established here.

Author "(correction)" claims checked against the code:

| Claim | Result | Evidence |
| --- | --- | --- |
| `default_model` is a unit's `default_for_unit` connection and `models[1]` | true, with a consequence the decision omits (F2) | `init_schema.sql:3850-3864`, pkey `:6421`; `company.rs:484-560` |
| "informed" is a sponsor row with `decider = false` | true | `department_roles`, `init_schema.sql:15937-15957` |
| `open_to_public` is stored on `principals` | true | `principals` table, `principals_public_agent_check` |
| four binding kinds plus an alias | true | `agent_capability_bindings.agent_binding_target_shape`, `:12511-12553`; `AgentBuiltinTool::name` |
| skill `files` is a jsonb column | true | `skills.files` |
| `ChannelWrite` is in `ports/channel.rs:19`; public is the `@public` token | true | `ports/channel.rs:14-34`; `use_cases/channel.rs:93-99`; `PUBLIC_PARTICIPANT` |
| `ChannelWrite` has no `kind`; a room is `create_room` with a roster | true | `RoomCreate`, `check_room_settings`, `channels_room_access` |
| unit slugs are not in `addresses` | true | `addresses_target_kind_check` (desk, principal); `departments_company_slug_key` |
| own desk is the `department:{id}` provisioning record | true, with undecided cases (F6) | `provisioning_department.rs:1-24`; `department.rs:340` |
| no read route checks management; `require_management` | true | `get_department_json` → `visible_department`; `ports/administration.rs:119-129` |
| `serde_json` has no `preserve_order`; `unsafe-libyaml` 0.2.11 locked | true | `Cargo.toml:9`, `Cargo.lock` (no `indexmap` under `serde_json`), `:5032` |
| bounds: depth 8, bindings 32, agent skills 16, room 64, sponsors 16, source 262,144 | true | constants in `department.rs:23`, `agent_capability.rs:10`, `agent.rs:6`, `channel.rs:171`, `department/roles.rs:126`, `rebase.rs:4` |

Assumptions challenged: that each reference kind is an identity (HTTP origin is not, F1; MCP slug, skill slug,
agent and person address are); that every person has an address (yes: `ensure_person_address_on` runs from
`create_person_principal_on`); that an origin cannot carry a credential (`HttpOrigin::parse` refuses userinfo,
path and query); that the non-manager `404` is uniform (a missing unit, a foreign tenant and a non-manager all
return `None` from `management_role`, so one error path, provided the route makes that call first); that a
count-bounded subtree fits the byte bound (it does not, F3); that the depth bound limits parser recursion (it
does not, F4).

Security constraints: credentials — no credential-bearing field in the type as decided, connections by slug,
origin or provider, test planned; untrusted input — byte bound before parse is decided, depth is not (F4); YAML
aliases — refused by an event pre-scan, plan acceptable, tests could be sharper (S1.2); management authorization
and `404` — decided and matches 01D.2.

Consumer fit: 02 (identity by slug, references, empty round-trip plan) — F1, F2, F5, F6; 03 (owners, round trip
in a second company) — F2; 04 (own desk wording 04A.2, `procedures` refused as unknown until p04 adds it:
consistent with 01A.3 because p04 extends the type) — F6; 05 (agent-origin public-access rule needs
`open_to_public`, `access`, `allowlist`: all present; the document bound against tool ceilings is 01B.2's check
at p05) — no finding.

Reviewed lightly, not exhaustively: the full column list each `= ANY($ids)` read will need; the room-creation and
budget write types against the exhaustiveness test (only `AgentWrite`, `ChannelWrite`, `SkillWrite`,
`DepartmentWrite`, `DepartmentEdit`, `GoalWrite` were read); `unsafe-libyaml`'s API was not read, so the
feasibility of the pre-scan is judged from the crate's role as `serde_yaml`'s backend, not verified; draft versus
published agent state on export was not traced. No evidence manifest applies to a gate.

### Outcome

**Changes required** for `10B-P01-D1` r1. Findings in [agent-review-findings.md](agent-review-findings.md):
actionable `10B-P01-D1-R1-F1` (medium), `-F2` (medium), `-F3` (medium), `-F4` (low to medium), `-F5` (low), `-F6`
(low); optional `10B-P01-D1-R1-S1`. The placement (D1.1), newtypes (D1.3), the route and authorization (D1.8) and
the failure behavior (D1.9) had no finding. Freshness at return: HEAD `964626c3`, status unchanged, the three
input digests unchanged.

### Process and instruction feedback

- Gate size was right: one format contract, reviewable in one round. The gate was warranted; four of the six
  defects would have been format changes after p02 existed.
- Useful in the author's record: marking each departure from the plan as "(correction)" made the claims checkable
  one by one, and all twelve storage claims were accurate. What was missing: the consequence of each correction
  for the consuming phases (F2, F6) and a uniqueness citation per reference kind (F1).
- Candidate instruction (scope: the skill's architecture-gate paragraph; evidence F1, F2, F6): a gated format
  decision lists, per reference, the constraint that makes it unique, and per corrected assumption, what each
  consuming phase does differently. One phase's evidence only; not yet a recurring failure.

## 10B-P01-D1-R2 — architecture-gate recheck, decision `10B-P01-D1` r2 (2026-11-28)

### Identity

- Workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "Gate 10B-P01-D1 r2 (2026-11-28) — changes
  from r1"; batch B1; stage correction recheck of the gate; follows `10B-P01-D1-R1`.
- Reviewer B: Fable 5.2 (`claude-fable-5-2`). Medium effort was requested; I cannot set it, and this round ran at
  low reasoning effort. No subagents.
- Phase `10B-P01`, same worktree and branch; HEAD `964626c3`, no code; status: only `plan/10-blueprints` records.
- Coordination revision 1, no notices (sha256 unchanged from R1). Inputs in
  [logs/10B-P01-D1-R2-inputs.sha256](logs/10B-P01-D1-R2-inputs.sha256): TASK.md `ac6679d3…f8e62d6`.

### Coverage and evidence

- Rechecked by finding ID against the r2 text; r1's unchanged decisions (D1.1, D1.3, D1.8, D1.9) reuse R1's
  inspection, which the unchanged HEAD supports.
- New code read for this round: `AgentWrite.tool_bindings` replace semantics (`use_cases/agent.rs:53-54`);
  `resolve_model_on` exists (`company_agent.rs:209`). Not re-verified: that the root has no `department:{id}`
  record (the author's claim; `provision_department_desk_on` is called from `department/lifecycle.rs:94` on
  create, which I did not trace for the root); the 8 × 2 + 8 nesting arithmetic was checked by reasoning only.
- Inspection only; no tests exist. A pass here would accept the verification plan, not its execution.

### Outcome

**Changes required** for r2. R1-F1, F2, F4, F5, F6 fixed as decisions; R1-F3 fixed for JSON. New:
`10B-P01-D1-R2-F1` (medium) and `10B-P01-D1-R2-F2` (low), optional `10B-P01-D1-R2-S1`; details and the R1
resolution updates are in [agent-review-findings.md](agent-review-findings.md). Follow-up to round R1: R2-F1's
workflow-binding half was present in r1 (`omitted` workflow tools beside an authoritative `tools` list) and R1
passed over it; R1's consumer-fit check compared reference kinds with 02 but not excluded list members with
02B.2. Freshness at return: HEAD and the three input digests unchanged.

### Process and instruction feedback

- The r2 delta format ("r1 stands except…", one bullet per finding ID) made the recheck quick and is worth
  keeping. Removing a field to close a finding (F1, F2) is cheap for the author and moves cost to the consumers;
  the recheck had to look for what the removal breaks. No instruction change supported beyond the R1 candidate.

## 10B-P01-D1-R3 — architecture-gate recheck, decision `10B-P01-D1` r3 (2026-11-28)

### Identity

- Workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "Gate 10B-P01-D1 r3 (2026-11-28) — changes
  from r2"; batch B1; stage correction recheck of the gate; follows `10B-P01-D1-R2`.
- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. No subagents.
- Phase `10B-P01`, same worktree and branch; HEAD `964626c3`, no code, so no artifact digest.
- Coordination: `plan/10-blueprints/COORDINATION.md` revision 2, notice `10B-C001` r1 (active; origin this gate;
  targets p02–p06, responses pending — p01 is not a target). Inputs in
  [logs/10B-P01-D1-R3-inputs.sha256](logs/10B-P01-D1-R3-inputs.sha256).

### Coverage and evidence

- Rechecked `10B-P01-D1-R2-F1`, `-F2`, `-S1` and the two carried notes against the r3 text and the notice; checked
  that the notice's four items state what r2 and r3 decide. Schema check for this round: `UNIQUE(agent_id,alias)`
  and `UNIQUE(agent_id,position)` at `init_schema.sql:12562-12563`. r1 and r2 decisions not changed by r3 reuse
  the inspection of rounds R1 and R2 (HEAD unchanged).
- Still unverified, as in R2: the root having no own-desk record; `unsafe-libyaml`'s API; the per-table read
  columns. Inspection only; this pass accepts the decisions and the verification plan, not any test result.

### Outcome

**PASS for decision revision `10B-P01-D1` r3.** No open actionable finding from rounds R1–R3. One optional
suggestion, `10B-P01-D1-R3-S1` (export and the 256-entry `omitted` bound), for the batch review. Freshness at
return: HEAD `964626c3`; TASK.md, COORDINATION.md and README.md digests equal the saved inputs.

To check at the batch review, from this gate: the three export-refuses-what-import-refuses cases (count, canonical
bytes, returned bytes, and `omitted` entries); explicit null in both encodings; the pre-scan at and over the nesting
limit under `scripts/stack-budget.sh`; the four-kind agent export; the agent-actor case reported NOT EXERCISED.

### Process and instruction feedback

- Three rounds for one gate. Rounds 2 and 3 each came from a removal or addition made to close the previous
  finding; the root cause was one missing check in r1 (reference identity and excluded list members against 02's
  replace rule). The R1 candidate instruction stands; no further change supported.

## 10B-P01-B1-R1 — batch review of B1 (01A–01D), 2026-11-28

### Identity

- Workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "B1 implementation (2026-11-28)"; review
  [REVIEW.md](REVIEW.md); batch B1; stage batch review; gated decision `10B-P01-D1` r3 (passed in `10B-P01-D1-R3`).
- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. No subagents.
- Phase `10B-P01`; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`. Phase start,
  review base and HEAD: `964626c3`; the whole batch is uncommitted working-tree change.
- Artifact digest `e77f4dc970818922a66b8c51721bfac04ddcb06617ac9072eec61fc1444dd000`, exclusion
  `plan/10-blueprints/phases/p01/docs`; recomputed by me at the start and again before returning — equal both times.
- Coordination `plan/10-blueprints/COORDINATION.md` revision 2 (sha256 `36c550b9…3e6a544`), notice `10B-C001` r1
  (targets p02–p06; p01 is its origin). TASK.md at review: sha256 `2e4b0367…a7883e1`
  ([logs/10B-P01-B1-R1-inputs.sha256](logs/10B-P01-B1-R1-inputs.sha256)).

### Coverage and evidence

Read in full: `yaml_scan.rs`, `parse.rs`, `document.rs`, `canonical.rs`, `export.rs`, `mod.rs`,
`ports/blueprint.rs`, `adapters/persistence/blueprint.rs` and its tests, the route diff and its tests, the diff of
every changed tracked file. Read in part: `document_tests.rs` (the null, nesting, bound-depth, exhaustiveness and
deepest-tree tests in full; the rest by name and mapping only) and `export_tests.rs` (the re-import test in full;
the rest by name). So the pure tests' assertions outside those are not individually confirmed.

Executed by me:
- `cargo +1.95.0 test --locked --offline --lib -- blueprint_` with the author's database and target directory:
  26 passed, 0 failed, 0 ignored ([logs/10B-P01-B1-R1-reviewer-tests.txt](logs/10B-P01-B1-R1-reviewer-tests.txt)).
  The three database tests and the route test ran (each would return early without a database; they finished in
  the run and the fixtures' queries executed — I did not separately prove the early-return branch was not taken
  beyond the author's statement and the nonzero run time).
- A scratch crate outside the repository (serde_yaml 0.9.34) round-tripping 23 awkward strings (CRLF, trailing and
  leading spaces, `null`, `~`, empty, NEL, U+2028, BOM, NUL, tabs): all re-read equal, and the null-like strings are
  emitted quoted, so the pre-scan's plain-null refusal does not reject export's own output.
- `check-evidence.py` on `logs/10B-P01-B1-R1.evidence.json` with the digest: valid, 8 PASS, 3 NOT EXERCISED.
- `snapshot.sh` twice.

Inspected, not run: `scripts/stack-budget.sh` (author's log `logs/b1-stack-budget.txt` read: 26 passed), fmt,
clippy, `cargo check --bins`, the neighbor route tests.

What was checked, by the coordinator's list:
- **Unsafe libyaml scan.** Compared with `unsafe-libyaml` 0.2.11 source and `serde_yaml`'s own use: initialize,
  UTF-8 encoding and input string are set the same way; `yaml_parser_parse` zeroes the event first, so a failed
  parse leaves nothing to delete; every successful event is deleted before return; the parser is deleted in `Drop`
  on every path; the scalar slice is read only for a plain scalar event and libyaml always allocates the value
  (`yaml_malloc(1)` for an empty scalar). Nothing that reaches `serde_yaml` can expand (aliases and anchors refused,
  merge keys are unknown fields, tags refused) or recurse past 48 levels. On a syntax error `serde_yaml` is asked
  for the message with `IgnoredAny`; the prefix it reads is the prefix the scan accepted. No defect found.
- **Every export re-imports.** `export` runs the parser's `validate` and the canonical byte bound; `encode` bounds
  the returned bytes; the adapter reads one past each bound. Confirmed by reading and by the YAML probe. `export`
  does not run `tidy`, so a stored value with surrounding whitespace (possible only by raw SQL) would re-import
  trimmed; not a finding.
- **Adapter.** One transaction, `SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY` as its first
  statement; every query carries `company_id = $1` on its driving table (two inner joins rely on foreign keys,
  S1.4); units, agents, skills, channels, members, roles, connections and archived children are limited one past
  their bound, budgets and knowledge counts are bounded by key; the own desk comes from the `department:{id}`
  record; a root's members are its agents only and export writes no root `members`.
- **Authorization.** `export_unit` calls `require_management(Unit)` before the read; a missing unit, a foreign
  unit, a foreign company and a non-manager all take the same `NotFound`. Route test: owner, admin, lead, deciding
  sponsor admitted; sibling lead, member, stranger, foreign company path, lead on a sibling unit refused; the
  use-case test refuses a foreign unit under the own company. The agent actor is NOT EXERCISED (owner p05).
- **Determinism.** Lists are sorted in `normalize`; tree order is depth first with siblings by slug; JSON keys go
  through `serde_json::Value` (no `preserve_order`); the digest is pinned by a literal test; YAML is rendered from
  the same normalized value.
- **Vacuous assertions.** Found one that matters (F1) and one fixture short of its promise (F2).

The eight implementation refinements: accepted (1, 2, 4 with the notice suggestion S1.1; 3 is stricter than the
gate and correct; 5–8 match the gate). NOT EXERCISED items accepted as declared: workflow-kind binding from the
database (the arm is two lines, read), agent-actor request, full suite (p07).

### Outcome

**Changes required** for artifact `e77f4dc9…4dd000`. Actionable: `10B-P01-B1-R1-F1` (low to medium), `-F2` (low),
`-F3` (low). Optional: `10B-P01-B1-R1-S1`. `10B-P01-D1-R3-S1` resolved (taken). No correctness, security or
tenant-scoping defect was found in the production code; the three findings are two verification gaps and one
repository rule. Details in [agent-review-findings.md](agent-review-findings.md).

### Process and instruction feedback

- Batch size was right for one review: about 2,700 lines of production code and 2,100 of tests, one contract.
- The author's record was useful: the eight refinements were stated as things needing judgment, and the mapping
  named tests with their decisive assertions, which is how F1 was found quickly (the row said "48 passes it").
- The gate did its job: no implementation finding traces to an undecided contract. Three gate rounds preceded
  this; none of their findings recurred in code.
- Candidate instruction: as F1's lesson. No other change supported.

## 10B-P01-B1-R2 — correction recheck of B1, 2026-11-28

### Identity

- Workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "B1 corrections for 10B-P01-B1-R2"; batch B1;
  stage correction recheck; follows `10B-P01-B1-R1`; gate `10B-P01-D1` r3.
- Reviewer B: Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run. No subagents.
- Phase `10B-P01`, same worktree and branch; phase start, review base and HEAD `964626c3`.
- Artifact `398eb855dde32effe9086c15ccb2eda97c33b880cb407748971b8bc2cb9e5a82`, exclusion
  `plan/10-blueprints/phases/p01/docs`; recomputed at the start and before returning, equal both times.
- Coordination revision 3, notice `10B-C001` r2 (items 5–8 added; targets p02–p06, responses pending; p01 is the
  origin). Inputs: [logs/10B-P01-B1-R2-inputs.sha256](logs/10B-P01-B1-R2-inputs.sha256).

### Coverage and evidence

- Rechecked by finding ID: the new depth test (read in full, with `nested_units`), the changed secret fixture and
  test (read in full), the split functions (by signature and line span, not re-read line by line), the two joins,
  the two raised constants, and the notice text against refinements 1, 2, 4 and the YAML rule.
- Not re-read: the unchanged parts of the batch. I did not diff the R1 and R2 artifacts file by file, so "no
  behavior change" in the F3 split rests on the author's statement and on the 27 passing tests, not on my reading.
- Executed by me: `cargo +1.95.0 test --locked --offline --lib -- blueprint_` → 27 passed, 0 failed, 0 ignored
  ([logs/10B-P01-B1-R2-reviewer-tests.txt](logs/10B-P01-B1-R2-reviewer-tests.txt)); `check-evidence.py` on
  `logs/10B-P01-B1-R2.evidence.json` with the digest → valid, 8 PASS, 3 NOT EXERCISED; `snapshot.sh` twice.
- Inspected only: the author's stack-budget log (27 passed at 2,048 KiB, the new test among them), fmt, clippy,
  `check --bins`.
- Still NOT EXERCISED, as declared: workflow-kind binding read from the database, agent-actor export (owner p05),
  full suite (p07).

### Outcome

**PASS for artifact `398eb855dde32effe9086c15ccb2eda97c33b880cb407748971b8bc2cb9e5a82`.** `10B-P01-B1-R1-F1`,
`-F2`, `-F3` fixed; `-S1` items 1 and 4 taken, the rest dismissed with accepted reasons. No new finding. Resolution
entries are in [agent-review-findings.md](agent-review-findings.md).

### Process and instruction feedback

- One correction round closed everything; the corrections came with a per-finding record and their own logs.
  No instruction change supported beyond the R1 candidates.
