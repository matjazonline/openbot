# Fix review 02 — Levels, folds and layer skills

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Source commit: `8dfd11f2`, [archived feedback-learning plan](../.archive/feedback-learning/README.md), phases p04–p05.
Status: proposed, 2026-12-16.

## Outcome

When this phase is done:

- Folded text keeps the level of what it absorbed, everywhere it renders and is shown.
- A fold changes only the scope it was proposed for, and an agent's pinned skill revision holds
  until the agent is republished.
- A department that cannot fold anything is not fold-due, and a declined fold is not re-proposed
  every pass.
- Which signals justified a learning, and whether any came from outsiders, survives retention.
- Skill history pages load a bounded summary, and diffs show every changed field.

## Findings

### 2.1 Folding learnings into a skill drops their access level (high, CONFIRMED (re-read))

Reported independently by three reviewers (folds, skills, web).

**Where:**
- `src/adapters/persistence/learning/fold.rs:377-415`: `max_absorbed_level` is used only to check
  the actor's clearance.
- `fold.rs:418-535`: the revision is written with no level; `skill_revisions` has no level column
  (init migration, `CREATE TABLE public.skill_revisions`).
- `src/adapters/persistence/skill/layer_skills.rs:806-1022` (`load_prepared_skills_on`): no read
  ceiling, no content-level raise. Practices are filtered
  (`learning/practices.rs:169`, `access_level <= read_ceiling`) and raise the content level
  (`agent_history/frozen.rs:137-142`, `agent_history/preparation.rs:133-147`).
- `src/application/use_cases/skill.rs:513-523`: revision history is shown to any manager of the
  skill's unit, with no clearance check.
- `src/adapters/http/pages/workflow_decision/forms.rs:444-450`: the review warning mentions unit
  visibility only.

**Scenario:** a level-6 desk rule ("client X: settlement capped at …") is folded into the desk
skill. Every later `agent.run` on that desk gets the text, including a level-0 run answering an
outsider, and the run's content level stays 0, so `knowledge.audience_below_content` cannot refuse
the reply. A level-2 manager of the skill's unit reads it in the revision history.

**Fix direction (D2.1):** skill revisions carry `access_level` (the highest absorbed for a fold;
the author's choice, default 0, for a hand edit). `load_prepared_skills_on` and `read_skill`
withhold revisions above the step's read ceiling and raise the run's content level for what they
render. History, diff and "Where used" mask text above the viewer's level. Folds into a skill that
renders on a public desk refuse anything above level 0.

### 2.2 A fold changes the skill everywhere it is attached (medium, CONFIRMED (re-read))

**Where:** `layer_skills` allows one skill on many targets
(`layer_skills_target_skill_unique` in the init migration). Attachments do not pin a revision; a
fold advances `skills.current_revision_id` (`fold.rs:155-180`), so every attachment renders it.
The pass checks only that the target is attached at the scope (`learning_steps/mod.rs:400-434`,
`gather.rs:954-977`); the manual fold checks the same (`fold.rs:184-231`).

**Scenario:** a desk-only fold into a department-owned skill also attached to the department layer
pushes that desk's rules to every desk in the subtree. The review card does not list the other
attachments.

**Fix direction (D2.3):** a fold may target only a skill attached solely to the fold's scope;
otherwise it creates a new skill. The review card and the manual Fold page list every attachment
of a proposed target.

### 2.3 Attaching a skill to a layer overrides the revision an agent pinned (medium, CONFIRMED (re-read))

**Where:** `layer_skills.rs:878-879` (the agent's item uses its pinned `revision_id`);
`:942-949`, `:961-966`, `:980-986` (layer rows use `current_revision_id`); `:999-1010` (dedup by
`skill_id`, last wins, so the layer row wins). "Where used" (`skill/revisions.rs:336-376`) still
reports the pin.

**Scenario:** agent X is published with skill S at revision 3. Someone attaches S to the
department layer. On every desk below it, X runs S's current revision, and later edits reach X
without a republish, contradicting plan 04's acceptance "an agent revision pins its skill
revision until republished".

**Fix direction (D2.2):** when the agent pins a skill that a layer also attaches, the agent's
pinned revision is kept and the layer row is reported as withheld ("pinned by the agent"). "Where
used" shows it.

### 2.4 Fold-due can never clear, so a department pays for a model call every interval (medium, CONFIRMED (re-read))

Reported by the folds and analysis reviewers.

**Where:**
- `gather.rs:733-795`: the chain count is `above + heaviest`, and `above` counts ancestors'
  rules, which this department cannot fold (`apply.rs:1667-1706`).
- `gather.rs:399-405`: a pass is `empty` (no model call) only when nothing is fold-due.
- Infeasible folds keep a scope fold-due: 8 skills already on the layer and none owned by the
  department (`apply.rs:858-868`, `gather.rs:930-1006`), every target at 16 KiB, a classifier
  fold-due at 15 examples beyond the 4 KiB step-skill limit.
- A declined fold is not recorded, so the next pass proposes it again and parks a new 7-day
  review, during which the department is busy.

**Scenario:** with 12 root rules plus 6 in a child, every enabled department in that subtree runs
a full-context analyst call every interval, forever, against the department spend cap it shares
with business runs.

**Fix direction:** count only rules the department can fold; skip the model call when no fold is
feasible; record declined folds (a digest of the absorbed set) and do not re-propose them until
that set changes.

### 2.5 The effectiveness numbers charge every rule for any feedback on a run (medium, CONFIRMED (traced))

**Where:** `gather.rs:511-533`, `review_view.rs:499-513` (a signal counts for every learning in
any step of its source run); `gather.rs:1026-1055` (`runs_with` over 30 days, `signals_after`
over this pass's ≤25 claimed signals).

**Scenario:** a new rule with `runs_with=1, signals_after=1` reads as always failing; the template
tells the analyst to retire on that ratio, and in auto mode it applied (fixed by D1.2). A rule that
suppresses feedback looks effective.

**Fix direction:** attribute a signal only to learnings of the layer it names (teach scope or
step key); compute both counts over one shared window; hide the ratio below a minimum sample. The
numbers never drive an automatic action.

### 2.6 Provenance is lost after 90 days while pass runs are kept forever (medium-low, CONFIRMED (re-read))

**Where:**
- `learning_sources` is written (`apply.rs:2117-2135`) and never read; it cascades from
  `learning_signals` (init migration, `learning_sources_signal_fk`), which the 90-day sweep
  deletes (`src/adapters/persistence/workflow/storage.rs`, `sweep_learning_signals`).
- `storage_retention_eligible.sql:51-62`: a run tree referenced by any learning or skill revision
  is never eligible, so every applying pass run, with its receipts (which hold signal text,
  `gather.rs:640-648`), is kept indefinitely.

**Fix direction:** store a provenance snapshot on the learning or revision (signal kind, external,
level, author, captured time) instead of a cascading link, and show it. Stop pinning pass runs:
the learning keeps its pass run id as a plain value, and pass-run receipts and payloads follow
the signal sweep.

### 2.7 Skill revision history loads every revision with its full files (medium, CONFIRMED (re-read))

**Where:** `src/adapters/persistence/skill/revisions.rs:242-262` (`list_revisions_on`: no `LIMIT`,
selects `instructions` and `files`); called on every skill open, save, restore and diff
(`src/adapters/http/routes/skill_library.rs:268,604`) and by the JSON route
(`skill_library/json.rs:128-133`). Every edit and restore copies the files into the new revision
(`skill.rs:405,429,517-556`). "Where used" covers every historical agent revision without a limit
(`revisions.rs:336-361`).

**Scenario:** a skill with 500 KiB of assets edited 200 times decodes about 140 MB per page view.

**Fix direction:** page history with summary columns; load the two diffed revisions by id;
"Where used" lists live agent revisions with a limit and a count of the rest.

### 2.8 Diffs show only instruction changes, and restore fails after a rename (low-medium, CONFIRMED (traced))

**Where:** `src/adapters/http/pages/company_skills.rs:312-319` diffs `instructions` only; the slug
is not stored on revisions (`skill.rs:452-460`). `restore_company_skill_on` (`skill.rs:467-576`)
copies old text without validation, then `Skill::validate` rejects frontmatter whose `name` no
longer matches the slug and surfaces `AppError::Internal` (a 500).

**Fix direction:** store the slug on each revision and restore it; diff every field with a file
manifest and hashes; validate before writing and answer 400.

### 2.9 Library skill edits ignore the expected revision (low, CONFIRMED (traced))

**Where:** `skill_library/bundles.rs:206-207` parses and drops `expected_revision_id`; the form
save (`skill_library.rs:860-870`) never reads it; `update_library_skill_on` (`skill.rs:578-654`)
takes none. Last writer wins.

**Fix direction:** require the expected revision on every library write, as company skills do.

### 2.10 The gather output has no size bound (medium, PLAUSIBLE)

**Where:** `gather.rs:336-380,445-500` loads every desk's learnings and every bound step with
active learnings; `gather.rs:892-1005` loads fold-skill bodies, up to 8 × 16 KiB per fold-due
layer. The worst-case test (`learning_pass_tests.rs:2675-2828`) covers one desk and one step.

**Scenario (inferred):** about 30 desks at cap, or 4 fold-due layers with full skills, exceed the
analyst's `max_context_bytes` (512 KiB) or the 1 MiB step output; the pass fails every interval.

**Fix direction:** step 1 builds the many-desk, many-step, fold-skill fixture and proves or drops
the failure. If it holds: cap each section, report what was cut, and keep the fixture as the
test plan 03 promised.

### 2.11 Heavy reads run under the company row lock (low, PLAUSIBLE)

**Where:** gather and apply hold `companies FOR NO KEY UPDATE` while parsing workflow YAML
(`learning_steps/mod.rs:321`, `gather.rs:474,579`); the fold's model-only checks parse every
workflow version's source (`skill/revisions.rs:70-88`, `fold.rs:572-618`);
`record_run_practices_on` sends one INSERT per practice inside `freeze_on`
(`run_practices.rs:74-99`, `frozen.rs:162`). `src/adapters/persistence/AGENTS.md` says the fence is
held only to recheck and write.

**Fix direction:** read before taking the fence, as the effectiveness prefetch already does
(`gather.rs:39`); insert run practices in one statement. Measure with `scripts/lease-budget.sh`.

### 2.12 A live step-skill check can block a frozen resume (low, PLAUSIBLE)

**Where:** `prepare_on` and `proof_on` validate live skills (`agent_skills.rs:229-239`) before
`restore_model_only_on` swaps in the frozen ones (`preparation.rs:117-121,209-212`). The orphan
move and publish moves check only the latest source (`fold.rs:1180-1264`, `definitions.rs:426-440`).

**Fix direction:** restore frozen skills before validating, and check moves against every
version still bound. Prove the path in step 1 or drop it.

## Steps

1. **Reproduce.** Through the real pass and the real preparation path: a level-6 fold rendered
   into a level-0 run; a fold into a skill shared with a parent layer; an agent pin overridden by
   a layer; a department fold-due only by ancestors (count analyst calls over three passes); a
   skill with many revisions and files (count bytes loaded). Prove or drop 2.10–2.12.
2. **Levels on revisions (2.1).** Column, ceiling filter, content-level raise, masked history.
3. **Fold scope and pins (2.2, 2.3).**
4. **Fold-due and effectiveness (2.4, 2.5).**
5. **Provenance and retention (2.6).** Together with phase 04 finding 4.2.
6. **Skill history (2.7–2.9).**
7. **Locks and bounds (2.10–2.12),** if proven.
8. **Docs.** `docs/learning.md` (levels, folds, effectiveness), `docs/agent-authoring.md`
   (pinned revisions), the fold warning copy.

## Focused checks

- The step-1 scenarios through the production entry points, with competing-writer tests for a
  fold racing a pin change and a fold racing a pass.
- `cargo test --locked --offline --lib -- learning_ layer_skill skill_` plus the agent-history
  preparation tests.
- `scripts/lease-budget.sh` if 2.11 changes lock scope.

## Results

Not started.
