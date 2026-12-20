# Fix review 04 — Blueprint and retention seams

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Source commits: `8dfd11f2` (feedback-learning) where it meets older features; `a782f1dc` (merge)
and `cb3019de` were checked and are clean.
Status: proposed, 2026-12-16.

## Outcome

When this phase is done:

- A Blueprint preview refuses what its apply refuses for learning-owned rows, and an export
  never carries a department's managed pass.
- Retention metrics and delete paths account for the run trees learning keeps.
- The shared learning analyst is managed from the root, not from whichever department enabled
  learning first.

## Findings

### 4.1 Blueprint preview passes changes that apply then refuses (medium, CONFIRMED (re-read))

**Where:**
- New refusals in writers that Blueprint apply shares:
  - a department's learning-pass schedule cannot be updated, enabled or deleted
    (`src/adapters/persistence/workflow/schedules.rs:71`, applied at `:419`, `:464`, `:639`);
  - a desk in `auto` learning mode cannot become public (init migration, mapped at
    `src/adapters/persistence/channel.rs:787`);
  - a publish refuses model-only steps whose attached step skills exceed 4 KiB
    (`src/adapters/persistence/skill/revisions.rs`, from `definitions.rs` `insert_version`).
- The Blueprint code has no learning awareness (no match for "learning" under
  `src/application/blueprint` or `src/adapters/persistence/blueprint*`). The binding and schedule
  reads export the pass binding and its schedule (`blueprint_bindings.rs:57-112,573-590`); the
  planner emits update and enable for a schedule matched by name (`plan/schedules.rs:83-109`) and
  can change a desk's access (`plan/channels.rs:496`); apply calls the guarded writers
  (`blueprint_apply/schedules.rs:76,94`, `blueprint_apply/channels.rs:156`).

**Scenario:** export a department while learning is on; turn learning off (the pass schedule is
disabled); re-apply the export. The preview shows a clean "enable schedule"; apply fails with
`learning.schedule_managed_by_department` and rolls back. The same happens when a document makes
an `auto` desk public. `src/AGENTS.md` requires "a preview runs the checks its commit will run".

**Also (PLAUSIBLE):** importing that export into another unit would create a learning-review
binding and an enabled schedule that no department's `learning_pass_*` columns track, possibly
written as `template: learning-review` (`blueprint_bindings.rs:282`). With 01 finding 1.2's fix
such a binding can no longer gather, but it would still run and fail every interval.

**Fix direction:** exclude bindings and schedules referenced by `learning_pass_binding_id` /
`learning_pass_schedule_id` from export and planning. Give the planner the desks' learning modes
and step-skill sizes so it refuses with the same codes at preview.

### 4.2 The retention-lag gauge freezes once learning pins a run (low, CONFIRMED (traced))

**Where:** `storage_retention_eligible.sql:53-62` skips run trees referenced by learnings or skill
revisions; `src/adapters/persistence/workflow/storage.rs:190-196` (`oldest_terminal_root`) still
takes `min(finished_at)` over all terminal roots.

**Scenario:** 90 days after the first productive pass,
`workflow_storage_oldest_terminal_root_finished_timestamp_seconds` stops moving. A retention-lag
alert fires forever or means nothing.

**Fix direction:** compute the gauge over eligible roots and report pinned roots as their own
metric. If 02 finding 2.6 stops pinning pass runs, this reduces to a check that the gauge moves.

### 4.3 Retention deletes may scan learning tables under the company lock (low-medium, PLAUSIBLE)

**Where:** `learning_signals` has only partial indexes on `run_id` and `pass_run_id`, which its
cascade and set-null foreign keys cannot use; `learnings` has no index on `(company_id,
pass_run_id)` or `(company_id, decision_id)` (init migration). `retire_on` locks the company row
(`storage_retention.rs:10-17`) and then deletes runs (`:47-50`).

**Fix direction:** `EXPLAIN` the cascade on a populated fixture; add plain foreign-key indexes if
it scans, and record the evidence as `src/adapters/persistence/AGENTS.md` asks.

### 4.4 One department's leads control the analyst every department uses (medium-low, PLAUSIBLE)

**Where:** `src/adapters/persistence/learning/pass.rs:601-651`: the first enabling creates the
company copy of `learning-analyst` homed in that department; later departments reuse it by slug.
Agent management follows the home unit (`agent_management_role`, init migration).

**Scenario:** a lead of department A edits the analyst prompt; department B's next pass uses it,
and in auto mode applies what it proposes (bounded by 01's fixes).

**Fix direction:** home the shared analyst at the root, so only company-level managers change it.
A copy per department is out of scope.

### 4.5 A test helper still compiles the template catalogue per call (low, CONFIRMED (traced))

**Where:** `src/adapters/http/routes/onboarding.rs:579` (test-only), left over by `cb3019de`.

**Fix direction:** use `shipped_catalogue()`.

## Steps

1. **Reproduce 4.1** through the real Blueprint preview and apply, both scenarios. Prove or drop
   the import case. Run the 4.3 `EXPLAIN`.
2. **Blueprint (4.1).** Exclusion and preview checks, with the same error codes as apply.
3. **Retention (4.2, 4.3)**, after 02 finding 2.6 decides what stays pinned.
4. **Analyst home (4.4) and the test helper (4.5).**

## Implementation notes

Start from the post-02 schema. Trace one export and the same document through preview and
apply before deciding which checks remain. Phase 01 changed access to the managed template.
Phase 02 changed skill visibility and which historical IDs survive deletion. Reproduce each
case on this tree and record the earliest actual refusal.

### 1. Keep managed resources out of Blueprint (4.1)

1. Under `src/adapters/persistence/`, start with `blueprint_bindings.rs::desk_bindings` and
   `desk_schedules`. Trace their callers through export and `blueprint_plan.rs::read`.
   Use company-scoped department references to exclude managed binding and schedule IDs
   **before** row limits, resource resolution, template inference and name matching.
   Include disabled rows. A pass can live on a desk other than the one the document author
   expects. Preserve ordinary bindings and schedules with similar names.
2. Follow `src/application/blueprint/export.rs::binding_schedules` and
   `plan/schedules.rs::schedule` under that module. Check dependent resources, procedures
   and paths that could emit a reference to an excluded binding. Export a department with
   learning on, disable it, preview and reapply the new export. Expect no managed operation,
   no dangling reference and no change to the disabled pass. Re-export to check stability.
3. Separately try a saved pre-fix document and a hand-authored managed template in another
   unit. If existing template resolution already rejects them, keep that test and record
   the reason. Otherwise refuse the reserved operation at preview and apply. Filtering a
   live row can turn an update into a create, so inspect the planned operations and count
   bindings and schedules afterwards. A managed-name collision must never create a second
   unowned pass. Keep writer guards for direct calls and changes after preview.

### 2. Compare the proposed state with the real writer (4.1)

Load the minimum required facts in the bounded Blueprint reads, carry them through
`src/application/ports/blueprint.rs::PlanInputs` to the planner, and reuse a pure policy
check with the writer where possible. Keep these facts internal to planning. Never export
learning bodies, hidden skill names or the analyst configuration to make validation work.

| Case | Evaluate in preview | Assert through mounted preview and apply |
| --- | --- | --- |
| Public desk | Compare the final access mode from `plan/channels.rs::desk_changes` with the desk's **stored** learning override. Match `channels_public_learning_mode_check` and `channel.rs` error mapping. | Explicit Auto → public is refused. Include inherited mode, explicit Review and a private desk as controls. A refused document changes no other rows. |
| Candidate model-only step | Use the candidate's model-only step keys and the sum of instruction **bytes** of current step attachments, grouped by company, workflow and step. Account for earlier planned edits to those skills. Mirror `skill/revisions.rs::check_workflow_publish_step_skills_on`. | Two attachments totaling 4,096 bytes pass. At 4,097 expect `skill.too_large_for_step`. Test a switch from agent to classifier or decision, multibyte instructions, another workflow with the same step key and an ordinary agent step. |
| Drift after preview | Re-read the same inputs during the normal apply validation and keep transactional checks. | Change the mode, binding or attached revision between requests. Expect a stale-plan or current policy refusal and full rollback. |

Check matching error codes where defined, document paths and useful messages. If a candidate
cannot reach publication through a supported Blueprint operation, record the traced route
and test its actual boundary. Avoid implementing an extra publication path for the fixture.

### 3. Measure retention after source snapshots (4.2, 4.3)

- Trace `src/application/workflow/storage.rs::sweep` through the maintenance port to
  `workflow/storage.rs::{retention_page,oldest_terminal_root}` and
  `workflow/storage_retention.rs::retire_on` under persistence. Use the same tree
  membership from `workflow_run_budgets` and post-02 eligibility conditions for measurement
  and retirement. Retain the locked final check in the delete transaction. A successful
  observation with no eligible roots reports the established zero value. A query failure
  must not publish a successful empty observation.
- Distinguish the retirement age cutoff (90 days) from durable blockers. Document the
  gauge's population and keep the existing timestamp units. If claims still pin terminal
  trees, count distinct protected roots separately, including a blocker on a child.
  Multiple claims on one tree count once. Avoid a query per root and avoid using the first
  retention page as a global gauge. Preserve the sweep cursor advancing past skipped roots.
- Build an older terminal tree with an outstanding claim and a younger eligible one, both
  beyond the cutoff. Check the metric before deletion, after the eligible tree retires,
  and after the claim clears and the older tree retires. Include a recent terminal root,
  an unrelated blocker and a productive pass with only historical IDs. Observe the actual
  monitoring sink as well as deleted rows. The skipped-attempt counter cannot measure the
  current number of protected roots.
- Inspect the final foreign keys and partial predicates before testing indexes. In a
  representative isolated phase database, collect table and index statistics, run
  `ANALYZE`, then use `EXPLAIN (ANALYZE, BUFFERS)` on the referencing predicates and a
  representative retirement delete inside a transaction ending in `ROLLBACK`. Record
  trigger timings and the matching and no-match plans. A top-level delete plan alone may
  hide the FK lookup. Check the remaining signal run cascade and pass-run set-null lookup
  across states. Add a plain company/ID index only for a demonstrated uncovered lookup.
  Repeat with the same distribution and report scan type, rows, buffers and lock time.
  Skip indexes for historical references removed in 02.

### 4. Place the shared analyst and reuse the catalogue (4.4, 4.5)

In `learning/pass.rs::resolve_analyst_agent_on`, distinguish explicit selection, reuse of
the default and creation. Trace `company_agent.rs::create_company_agent_on` and
`resolve_model_on`. The built-in creation path already supports
`AgentCreationPlacement::Unplaced`, which resolves the root default and places the agent
at root. Check authorization and use the existing placement path. Keep explicit choices
subject to `validate_selected_analyst_on`. Verify a reused default's home before sharing it.
Treat a conflicting child-owned slug as a configuration problem. Preserve ownership of
custom agents and avoid silent reassignment.

Enable first from child A, then sibling B. Verify one shared root agent, successful passes
for both, denial of an edit by A's local lead and success by a root manager. Include two
competing first enables, a child-only model default with no usable root default, and an
explicitly selected reachable analyst. Check a failed enable leaves no partial binding,
agent or schedule. In the onboarding route test helper use
`src/adapters/workflow_source.rs::shipped_catalogue()`, which returns an `Arc` already.
Run the test that builds that fixture.

## Focused checks

- Blueprint preview/apply tests for both 4.1 scenarios through the mounted routes.
- `cargo test --locked --offline --lib -- blueprint run_retention storage_tests learning_pass agent_direct_address_onboarding_completion_reads_back_the_principal`.
- Run `scripts/blueprint-hold-budget.sh --offline` when changing work under Blueprint
  locks and `scripts/lease-budget.sh --offline` for hot delete changes. Keep the actual
  before/after plans with the results.

## Results

The pre-fix Blueprint replay ran two mounted preview-handler cases on
`openbot_fr16_p03_author_verify`. Both failed their intended assertions. The
export carried the managed pass as a procedure binding with its schedule.
After disabling Learning, preview offered to enable the schedule. The other
preview proposed both desk access changes, including the desk with its stored
Auto override. The initial replay reached preview only.

The retention baseline used 100,000 signal rows in a separate database. The
two foreign-key probes each scanned past 24,999 nonmatching rows. Plain
company-and-ID indexes made both point lookups. The rollback-scoped delete
showed trigger times of 5.757 and 7.585 ms before, and 0.046 and 0.332 ms
with the indexes. See [baseline plans](phases/p04/docs/logs/learning-signal-fk-baseline.txt)
and [index plans](phases/p04/docs/logs/learning-signal-fk-index-probe.txt).

The candidate filters managed references before export and plan matching. It
rejects the reserved template and managed procedure ID, checks the stored desk
override, and counts candidate step skill bytes after earlier planned skill
edits. Retirement and observation share the same tree eligibility predicate.
The Analyst copy uses the existing root model and placement path. A reused
default must still belong to the root. The init migration applied on
`openbot_fr16_p04_author_verify`; focused tests are running.

The focused database run passed nine of ten tests, including the public desk
preview and stale apply, the 4,096/4,097-byte publication boundary, storage
observation and deletion, both root analyst cases, and the onboarding fixture.
The managed export test applied successfully, but its rename affected both the
unit and its own desk. The fixture now replaces only the first matching name.
The broader Blueprint, run retention, storage and Learning pass run finished
with 294 passes, four failures and five ignored tests. Two older authority
fixtures needed initial root provisioning before transferring pass operation
to their local leads. In the first-enable race, the contending request hit
the existing company lock deadline, so the test retries that response after
its peer commits and still checks that both use the same analyst. The
reviewed apply timeout passed in a one-test rerun. The authority fixtures,
race and managed export are queued for recheck.

The managed export and apply recheck passed, as did the competing first enables.
The next authority and clearance replays still failed when a local lead switched
the pass to Auto after root provisioning. Pass setup requested initial publication
of the root analyst even when its publication already existed. Pass setup now
checks publication history before requesting an initial publication. Publishing
still requires the agent's management authority. Both regression cases and the
competing first enables passed in the primary focused test run.

The full database sweep identified three fixtures that still used the old
placement or eligibility setup. The clearance case now provisions the shared
analyst under the root before handing off operation. The fold case keeps its
skill consumer in the desk's department so the consumer can publish the pin.
The delivery retention case now drives `retire_tree` before and after the
provider confirms delivery. It checks refusal while delivery is pending, then
successful retirement and preservation of the delivered message. Both Learning
cases and the retention case passed their focused reruns at the stock 2 MiB
stack size.
