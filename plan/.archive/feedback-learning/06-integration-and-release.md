# 06 — Integration, documentation and release

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Part of [feedback-learning](README.md). Runs after 01–05.

## End-to-end journeys

Database-backed, with the prefix `learning_e2e_`, using the scripted model and scripted effects:

1. **Auto on a members-only desk.**
   - A reviewer rejects a draft with a teach mark ("always CC finance on refunds", desk scope).
   - The scheduled pass auto-applies a desk learning.
   - The next `agent.run` on that desk has it in its preamble and in `run_practices`.
   - Another desk in the same department does not.
2. **The outsider rule on a public desk.** The same feedback in a department set to `auto` produces
   a review decision. The reviewer edits the text and approves, and exactly the edited text is
   applied with origin `reviewed`.
3. **A classifier correction.**
   - A teach mark names the `route` step and the right label.
   - After review, the classify step's prompt has the corrected example.
   - The `agent.run` steps on that desk do not.
4. **An agent suggestion.** On an internal thread, a member says "from now on quote in EUR". The
   agent calls `propose_learning`; the pass proposes; review approves; the next run has the rule.
5. **Inheritance and order.** A root learning, a department learning and a desk learning all reach
   a desk two levels down, in that order, with the step's learning last.
6. **Levels.** A learning from level-6 work is absent for a level-0 run. For a level-6 run it is
   present and raises the run's content level.
7. **A fold.** A desk near its cap gets a fold proposal. Approval writes a skill revision attached
   to the desk and retires the absorbed learnings. The next run lists the skill revision and not
   the learnings.
8. **Restoring a skill.** The next run uses the restored text, and a resumed run keeps the text it
   had.
9. **A renamed step.** A new version renames `draft` to `compose`, with a move. The learnings follow,
   and nothing is orphaned.
10. **A quiet pass.** No signals: the pass ends with zero model calls.

## Browser protocols

Cover:
- the Learning section (modes, add, retire, status);
- desk settings;
- the decision page teach fieldset and review view;
- the skills page history, diff and restore;
- the publish view with orphaned practices.

Run `./scripts/check-css.sh`.

## Documentation

- New `docs/learning.md`:
  - what learnings, signals and layer skills are;
  - modes and the outsider rule;
  - caps, chain cap and folding;
  - levels;
  - how to enable a pass (agent, interval, `run_as`);
  - reading the status (`skipped_above_level`, dropped signals);
  - how to turn it off and retire learnings.
- `docs/departments.md`: learnings and skills on departments and desks, and who manages them.
- `docs/workflow-language-v1.md`:
  - the `learning.gather` and `learning.apply` rows;
  - `approval_step`;
  - the `read_skill` exception to "a step cannot add capabilities";
  - which model steps receive which layers.
- `docs/agent-authoring.md`: `propose_learning`, skills on demand, and agent versus layer skills.
- `docs/workflow-operations.md`: pass failures and spend, and the signal cap as the early warning.

Name only configuration and checks the application actually reads and enforces.

## Release gate

Run once after everything is in:

```sh
./scripts/check.sh
./scripts/stack-budget.sh
./scripts/check-css.sh
```

Plus the browser protocols above. `stack-budget.sh` matters here: the prepared agent grows with
practices and skill listings. If it fails, shrink what the preparation chain keeps on the stack
before touching `STACK_BUDGET_KIB`, and record the reason.

Record every command, its result and the executed-test count in this file. Name any check that
could not run, and do not claim full verification without it.

### Release gate record (2026-12-15, p06 round `FBL-P06-B1-R5`)

`./scripts/check.sh` (runs `stack-budget.sh`, `check-css`, the browser protocols, lease and
blueprint hold budgets) on Node v24.22.3; full triage in
[the phase 06 task record](phases/p06/docs/TASK.md) §9. The detailed logs were removed
during archival and remain in Git history under `plan/feedback-learning/phases/` at
commit `e16e4d87`.

- Database-backed suite: 6131 passed, 4 failed, 41 ignored. Three are load timeouts that pass
  alone; `room_budget_history_with_little_left_…` fails on untouched `main` too.
- Stack budget (2 MiB): no overflow. 6126 passed, 9 failed for reasons unrelated to the stack; all
  pass alone at 2 MiB except the same pre-existing `room_budget_history_…`.
- Browser protocols: 53 of 56 passed. `html-injection` (`/chat-mirror`) and `room-composer` fail
  identically on `main`; the departments building-view test passes alone (32/32).
- Blueprint hold budget: failed because the test helper compiled every shipped template inside
  the timed apply, and this plan added the fifth. Fixed by compiling the test catalogue once per
  process; no budget raised. Passes 5/5 afterwards.
- Retained workflow evidence and attribution browser integration: fail identically on `main`.
- Not run (environment): reproducible plugin package (pins Node 24.21.0 exactly), query statistics
  prerequisites (`pg_stat_statements` not preloaded), Docker production images, memory and
  attribution extracted suites (need Python ≥ 3.11), managed Doop service (needs a sandboxed
  system Chrome).

Full verification is therefore not claimed for those gates.

After merging `origin/main` `28f86caa` (2026-12-16): the full DB suite gave 6140 passed, 8 failed.
One was a second test helper compiling the template catalogue inside a lease (fixed). One is the
pre-existing `room_budget_history_…`. The other six were load timeouts that pass one at a time.
Browser protocols and the remaining `check.sh` gates were not rerun on the merged tree.

