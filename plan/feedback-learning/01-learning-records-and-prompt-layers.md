# 01 — Learning records and prompt layers

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Part of [feedback-learning](README.md). First phase; nothing depends on it being automatic yet.

## Outcome

A manager can add, edit and retire learnings for a department, a desk or a workflow step, and set
each department's and desk's learning mode. Every model step prepared after that sees the learnings
for its layers, in order from root to step, filtered by level and frozen with the step. Nothing is
captured or analysed yet; that is 02 and 03.

## Batch A — Storage, modes and caps

1. **Modes** (init migration, edited in place):
   - `departments.learning_mode text NOT NULL DEFAULT 'off'`, one of `off`/`review`/`auto`, and
     `departments.learning_revision bigint`, which fences mode changes.
   - `channels.learning_mode text NULL`, where NULL inherits. Desks only: a room is refused by a
     CHECK on the channel kind. Public desks cannot store `auto`:
     `CHECK (learning_mode IS DISTINCT FROM 'auto' OR access_mode <> 'public')`.
   - Effective desk mode: the desk's own mode, else its department's. On a public desk, `auto`
     reads as `review`. Implement it once in SQL (`learning_mode_effective(company, channel)`) and
     use it from Rust. The mode only governs capture and analysis (02, 03). Active learnings are
     rendered whatever the mode; to stop one, retire it.
2. **`learnings` table** (rows never change except their retirement):
   - `scope`: `department` (`department_id`), `desk` (`channel_id`) or `step` (`workflow_id` plus
     `step_key`, the step's name in the workflow source). Enforce the shape with CHECKs.
   - `kind`: `rule`, or `example` (step scope only). An example has a `label`: the right choice or
     label, 1–140 bytes, the same bound as a decision choice.
   - `text`: 1–512 bytes after trimming. Learnings are single rules; longer guidance is a skill (04).
   - `access_level smallint` 0–9.
   - `origin`, one of:
     - `manual`;
     - `reviewed`, with `decision_id`;
     - `automatic`, with `pass_run_id`.
   - `created_by`: provenance checked by `valid_creation_provenance`.
   - `state`: `active` or `retired`, with `retired_at`, `retired_by` and `retired_reason`
     (`manual`, `superseded`, `folded`, `orphan_retired`).
   - `replaces_id` points at the row an edit superseded. At most one active row replaces any row.
   - Foreign keys cascade with the department, the desk and the workflow definition.
   - Index the active rows per scope.
3. **Edits supersede.** Editing retires the old row (`superseded`) and inserts the new one in one
   transaction, guarded on the old row still being active. Runs that recorded the old ID keep
   pointing at its exact text.
4. **Caps**, as constants in one module (`src/application/learning/limits.rs`):
   - department scope: 12 active rules;
   - desk scope: 20 rules;
   - step scope: 10 rules and 20 examples;
   - **chain cap:** at most 24 department rules along any path from the root to a desk.

   An add at a cap is refused with `learning.cap_reached`; an add that would break the chain cap on
   any department path below is refused with `learning.chain_cap_reached`, naming the deepest
   department affected. Check the chain with a recursive query bounded by the existing 8-level
   department depth.

   Writers take the scope's owner row (department, desk or workflow definition) `FOR UPDATE`
   before counting, so concurrent adds cannot both take the last slot.

   **Worst case:** 24 + 20 + 10 rules of 512 bytes is about 27 KiB for an `agent.run`. A classifier
   gets about 18 KiB (10 rules, plus 20 examples with labels). A test asserts these fit the smallest
   supported model's context after the history floor. Raising a cap must make that test fail first
   (see "A raised limit…" in `AGENTS.md`).

## Batch B — Authority and commands

1. Application module `src/application/learning/` with ports and use cases: list, add, edit
   (supersede), retire, and set the department or desk mode. Persistence lives in
   `src/adapters/persistence/learning/`.
2. **Who may change a scope:**
   - department scope: `manages_unit` on that department (`src/application/ports/administration.rs:84`);
   - desk scope: `manages_unit` on the desk's current department;
   - step scope: `ManagementTarget::Definition(workflow)`. Under the bound-procedure rule, that is a
     manager of any department with a current active binding, else the managing department.

   Anyone else gets the usual 404.
3. **Mode changes** check `learning_revision` and record who changed it, when, and a reason of
   1–500 characters, like the memory capture settings.
4. **Viewing.** The managers of a scope see its learnings. A learning above the viewer's access
   level shows as a restricted placeholder with its scope and origin, never its text.

## Batch C — Rendering into every model step

1. **Loading.** In `candidate_on` (`src/adapters/persistence/workflow/agent_history/preparation.rs:233`),
   load the practices for every model step kind (`ModelStep::{AgentRun, Classify, Decide}`,
   `src/application/workflow/registry/mod.rs:91`):
   - **`agent.run` on a desk:** department rules from the root down to the desk's department, then
     the desk's rules, then the rules of this step (the run's workflow definition and the activated
     step key).
   - **`ai.classify` and `decision.agent`:** only this step's rules and examples.
   - A run with no desk gets only step learnings.
   - Include only learnings at or below the step's read ceiling (the one memory recall uses).
     Raise the run's content level to the highest one included, with `raise_content_level_on`
     (`src/adapters/persistence/workflow/knowledge.rs:411`), in the same transaction.
2. **`PreparedAgent::with_practices`** sits next to `with_department` (`src/application/workflow/agent.rs:309`).
   It accepts every model step, but refuses non-step layers for `Classify` and `Decide`.
3. **Rendering** in `preamble` (`agent.rs:601`), after the department context and before the scopes
   and skills, most specific last. The closing untrusted-data sentence stays last.

   ```text
   Practices this company asks you to follow; later entries are more specific:
   Company:
   - …
   Department Sales (sales):
   - …
   This desk:
   - …
   This step (draft):
   - …
   ```

   Classifier examples render as `Corrected example: "<text>" → <label>`. Learnings are
   company-managed text, so they render as instructions, like the charter.
4. **Freezing.**
   - Serialize `practices` (IDs, scope, text, level) into the prepared document and raise
     `PREPARED_AGENT_VERSION` from 9 to 10 (`agent.rs:29`).
   - Update every strict reader in the same change: `agent_history_preparation_valid` in the init
     migration, the checkpoint readers (`agent_history/checkpoint.rs:47,128`) and the projection
     (`agent_history_views/projection.rs:82`).
   - Restore from the saved document in `agent_history/frozen.rs:63`; never reload. Prove it with a
     real preparation and checkpoint on a freshly migrated database.
5. **Run inspection.** The run's step view lists the practices the step had, with scope, origin and
   ID. Text is shown under the viewer's level.

## Batch D — Management views

1. **Department workspace** (`src/adapters/http/pages/department_workspace/`): a Learning section
   with:
   - the mode (off, review, auto) and a one-line explanation of the outsider rule;
   - the department's active rules with origin and level;
   - a desk-by-desk summary;
   - add, edit and retire forms;
   - retired history.
2. **Desk settings** (`src/adapters/http/pages/channel_settings.rs`): the mode override (inherit,
   off, review, or auto where the desk is not public) and the desk's learnings.
3. **Workflow page:** step learnings grouped by step key, and orphans (a step key that the active
   version no longer has; see 05).
4. **JSON API** following the existing department routes: list, add, supersede, retire, set mode.
   Document only fields the application reads.
5. Forms use the existing CSRF and accessible label patterns. Rebuild the stylesheet for new classes.

## Focused checks

Database tests use the prefix `learning_`:

- scope shapes, bounds, and the public-desk `auto` CHECK;
- effective-mode resolution, including a public desk under an `auto` department;
- authority: a non-manager gets 404; a parent department's head manages the child's learnings;
  step scope follows the active-binding rule;
- scope cap and chain cap, including a deep descendant;
- **competing adds for the last slot:** two tasks, exactly one succeeds;
- supersede racing retire on the same row: one wins, and the other gets a conflict;
- render order root → desk → step; classifiers get only their step;
- level filtering, and the raised content level;
- frozen restore equality after a learning is retired mid-run;
- the worst-case size test;
- cascades on department, desk and workflow deletion.

Also run the existing `agent_department_` and `agent_history` tests, and the format-version path on
a fresh migration (preparation, then checkpoint, then resume). Run `./scripts/check-css.sh` after
the views.

## Acceptance

- A manager-added desk rule appears in the next prepared `agent.run` on that desk, and nowhere else.
- A classifier step sees only its own rules and examples.
- A level-6 learning never reaches a step whose ceiling is below 6. Reaching a level-6 step raises
  that run's content level to 6.
- A run's steps keep the practices they were prepared with.
