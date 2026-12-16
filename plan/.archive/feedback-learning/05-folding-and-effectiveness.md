# 05 — Folding, effectiveness and steps that disappear

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Part of [feedback-learning](README.md). Depends on [03](03-analysis-review-and-auto-apply.md) and
[04](04-versioned-skills-on-every-layer.md).

## Outcome

The fast layer keeps feeding the maintained one:

- learnings near a cap are folded into a skill revision that people review;
- learnings that keep failing, or are never used, are proposed for editing or retirement;
- when a new workflow version renames or drops a step, its learnings and skills are moved or
  retired on purpose, never lost silently.

## Batch A — Recording what each step followed

1. **`run_practices`:**
   - `company_id`, `run_id`, `execution_id`;
   - `learning_id` or `skill_revision_id`;
   - `layer`.

   It is written in the preparation transaction from the same data frozen into the prepared
   document. The caps from 01 and 04 bound it, and it cascades with the run. The run view and the
   effectiveness inputs read it instead of parsing prepared documents.
2. A learning's and a skill revision's pages show recent use: run count and the latest runs, under
   the viewer's access.

## Batch B — Folding learnings into skills

1. **Gather** (03) marks each scope at 75 % or more of its cap as `fold_due`. For those scopes it
   includes their active learnings and their attached layer skills with current text and revision.
2. **The analyst's output** gains `folds[≤2]`. Each fold has:
   - the target: an existing layer skill of the scope, or a new skill in D attached to the scope;
   - the complete new instructions, at most 16 KiB;
   - the learning IDs it absorbs.
3. **Folds always go to review,** whatever the mode. Apply with an approved decision, in one
   transaction:
   - write the skill revision (`decision_id` set), or the new skill, its revision 1 and its
     attachment;
   - retire each absorbed learning with `retired_reason = folded` and `folded_into` (a foreign key
     to `skill_revisions`).

   The whole fold is refused with `learning.changed` if any absorbed learning is no longer active,
   or the skill's current revision moved since gather.
4. **At a cap,** adds become `needs_review` with reason `fold_needed` (03). A manual add at a cap is
   refused with a link to **Fold**: a manager selects learnings, writes or edits the skill text, and
   saves, in the same transaction as above. A manager's own fold needs no decision.
5. **Step scope folds into a step skill.** For a classifier step, a fold may also become a note
   proposing new label descriptions in the workflow (Batch E).

## Batch C — Effectiveness

1. **Gather** adds, for every active learning in D's scopes:
   - `runs_with`: the number of runs in the last 30 days that had it;
   - `signals_after`: claimed signals whose source run had it.
2. **The analyst** uses these to propose editing or retiring a rule people keep correcting despite
   it. Learnings older than 90 days whose scope had no runs are listed as idle, for retire proposals.
3. **The review view** shows those counts next to each edit or retire item, so a reviewer sees the
   evidence, not only the model's claim.

## Batch D — Steps that disappear in a new version

1. **At publication** (the shared publish path, `definitions::publish_on`), compare the new
   version's model step keys and classifier labels with the active version's. Collect the step
   learnings, examples and step skills whose step, or label, the new version removes.
2. **The publish view** lists them. The publish command accepts `practice_moves: [{from_step, to_step | retire}]`
   and applies them in the publication transaction:
   - a move supersedes each learning with the new step key, and re-points step skills;
   - examples need their label to exist in the target step;
   - otherwise the publish is refused with `learning.label_missing`.
3. **Learnings not moved** stay active but are not rendered. The workflow page lists them as
   orphaned, with move and retire actions. If a later version brings the step key back, they apply
   again; the page says so.

## Batch E — Structural notes

1. Notes from the analyst (03) and classifier label proposals (Batch B5) appear on the review
   decision.
2. A reviewer who manages the workflow gets **Open draft**: the workflow editor opens a draft with
   the note shown beside it.
3. Nothing edits workflow source automatically. Publication follows the existing lifecycle.

## Focused checks

Database tests use the prefix `learning_fold_`:

- a fold retires exactly its absorbed learnings and writes one revision;
- **a fold races a manual retire of an absorbed learning:** the fold is refused whole;
- **a fold races a skill edit:** refused;
- a manual fold;
- a manual add at a cap links to Fold;
- `run_practices` matches the prepared document;
- effectiveness counts from known fixtures;
- publication with moves, retires, a missing label, and orphans left as they are;
- an orphan applies again when its step key returns.

Also run the existing workflow publication tests and the browser protocols for the publish view and
the review view.

## Acceptance

- A scope at its cap gets a fold proposal on its next pass instead of a growing list.
- A reviewer sees, per proposed edit or retirement, how often the rule was in place and still
  corrected.
- No learning or step skill disappears because a step was renamed. Each one is moved, retired, or
  visibly orphaned.
