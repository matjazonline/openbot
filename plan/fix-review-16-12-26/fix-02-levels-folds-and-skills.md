# Fix review 02 — Levels, folds and layer skills

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Source commit: `8dfd11f2`, [archived feedback-learning plan](../.archive/feedback-learning/README.md), phases p04–p05.
Status on 17 December 2026 — batch 1 accepted, batch 2 design settled.
Resume at [the remaining work](#implementation-notes-for-the-remaining-batch).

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

## Original scope and steps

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

## Implementation notes for the remaining batch

Start with the [handoff](phases/p02/docs/HANDOFF.md) and the last six paragraphs of
[decision r2](phases/p02/docs/logs/FR16-P02-B2-G2.decision.txt). The findings above describe
the original code. Use the symbol names below against the working tree. Paths starting in
`learning/`, `skill/` or `workflow/` in these notes are under `src/adapters/persistence/`.

### 1. Establish the baseline and reduce the work under lock (2.10, 2.11)

- Reproduce inherited pressure and large gather as described in the handoff. Add a many-step
  case as well. Capture the first failing stage, encoded bytes, node and list counts, terminal
  reason and analyst calls. Distinguish invalid setup from a real limit. Record a disposition
  for each performance hypothesis, including cases you cannot demonstrate.
- Start the write change in `learning/run_practices.rs::record_run_practices_on`. Keep
  `expected_keys` as the single deduplicated set used for writing and checking a checkpoint.
  Bind equal-length arrays of nullable learning IDs, nullable revision IDs and layers in one
  traversal. Use one `INSERT … SELECT … FROM unnest($4::uuid[], $5::uuid[], $6::text[])` with
  the same company, run, execution and conflict behavior. Preserve the existing transaction,
  replacement before the first model-only checkpoint and exact set comparison on replay.
  Check empty, duplicate and mixed entries. Count INSERT executions for a multi-row freeze
  using isolated query statistics or a statement-level test probe. Compare actual stored
  tuples before and after retry, including an ambiguous commit.
- In `workflow/learning_steps/gather.rs`, batch counts by tenant and scope. Pair workflow ID
  **and** step key in the join. Fetch source metadata once per distinct workflow. Capture
  the following different inputs before expensive parsing. Recheck them after acquiring the
  existing locks in their current order.

| Consumer | Facts that must still match |
| --- | --- |
| Gather step labels and kinds | Selected published version ID, or draft revision and continued absence of a published version if using the draft. |
| Manual/reviewed fold, step attachment, skill edit and restore | Draft revision, complete set of stored published version IDs, relevant attachments and current revisions. See `skill/revisions.rs::step_is_model_only_in_any_source_on`. |
| Publish and orphan move | Candidate source or draft revision plus active bindings, configurations and their selected versions and affected attachments. Keep `step_is_bound_model_only_on` semantics even when the latest version is less restrictive. |

On drift, restart from a fresh read where retry is supported, otherwise return the normal
stale-write refusal before mutation. Keep current audience, ownership, archive, lease and
capacity checks under lock. Trace both `apply_on` and `apply_fold_on` for secondary source
parses. Pause between prefetch and lock, commit a second writer's publish, rebind or attachment
change, then resume. Assert fresh labels or a clean refusal, no partial retirements, and a
still-bound classifier's byte limit. Record statement counts and lock-held time for the affected
entry point. The default `scripts/lease-budget.sh --offline` filters cover shared operations
and need this direct evidence for learning paths.

### 2. Retain source metadata without retaining the pass (2.6)

Edit the init migration and the writer together. Keep the company/learning owner and
`(company_id, learning_id, signal_id)` key of `learning_sources`. Replace its cascading
signal dependency with original channel ID, kind, external flag, access level, author and
capture time from the signal. Distinguish capture time from insertion time. Keep free text,
reason and model input out of the snapshot. In `insert_learning_sources_on`, select the
distinct validated source IDs from this company's claimed rows for this pass in the same
transaction as the new learning. Check the inserted set against the expected set. A missing
source must roll back the affected write. Test add and supersede. Preserve the old row's
evidence through retirement and follow the retired learning's `folded_into` for fold history.

Detach these four historical references from live foreign keys **and** the corresponding
exclusions at the end of `workflow/storage_retention_eligible.sql`. Preserve origin and
retirement shape checks, tenant verification when writing, and the UUID values.

| Exercise through the managed pass | Historical reference |
| --- | --- |
| Automatic add | `learnings.pass_run_id` |
| Approved change | `learnings.decision_id` |
| Reviewed retirement | `learnings.retired_pass_run_id` |
| Reviewed fold | `skill_revisions.decision_id` |

Keep the `learning_signals.state = 'claimed'` protection and other independent retention
guards. Update the old pin expectation in
`learning_pass_retention_protects_runs_with_learnings_and_source_run_cascade`. Keep its
source-run cascade and surviving-learning assertions. For each row above, sweep handled
signals and retire the eligible tree through the storage APIs. Confirm receipt, payload
and run removal, then open a surviving management view.
Batch-load sources for the returned page. Test separately for a viewer who can see the result
after an authorized lowering, a viewer cleared for both, and a viewer who lost channel access.
Apply the source level and current original-channel policy even after signal deletion. Return a
generic restricted source for a denied or deleted channel. Propagate operational errors. Render
a run or decision link only after checking current existence and access. Check HTML and JSON
for hidden IDs and authors. Also show a claim still blocks retirement until disposition.
[Phase 04](fix-04-blueprint-and-retention-seams.md) measures the surviving blockers.

### 3. Move effectiveness to human review (2.5)

Remove the prefetch, per-learning fields and retirement advice from gather, its registry
schema, `src/application/workflow/templates/learning-review.yaml` and any analyst prompt or
fixtures consuming them. Replace obsolete prefetch tests with viewer tests. Inspect the
actual scripted analyst request for absence of `runs_with`, `signals_after` and `idle`.

In `workflow/learning_steps/review_view.rs`, replace per-item `load_item_effectiveness_on`
reads with one batched result keyed by visible edit/retire target. Use one immutable pass
cutoff (for example the pass run's creation time) and the same half-open preceding 30 days
for practice use and signal capture. Apply current viewer permissions on every read.

1. Deduplicate eligible `run_practices` by company, learning and visible run. That set gives
   the denominator. Count a run once in the numerator if at least one authorized signal on
   that run matches the learning's scope. Include unclaimed signals. Filter by signal level
   and current channel access before counting.
2. An explicit `scope_hint` wins. Match department by department ID, desk by channel ID, step
   by workflow ID plus step key. Without a hint only a named step can match. A desk hint on
   a signal with a step must still count only for the desk.
3. At four runs hide both numbers and the ratio. At five show them as runs and runs with
   matching feedback. Render idle independently in `pages/workflow_decision.rs` and
   `pages/workflow_decision/forms.rs` using the existing age and scope-use rule with
   viewer-authorized inputs. Test two matching signals on one of five runs yield 1/5,
   another scope on that run gets zero, post-cutoff feedback changes neither number, and
   loss of access recomputes what the viewer can see. Exercise idle with no sample.

### 4. Select a bounded, actionable gather (2.4, 2.10)

Work in `gather_on`, `load_caps_on`, `load_fold_skills_on` and the shared fold checks.
Preserve the fenced receipt fast path, one active pass per department, claim order and the
transaction that saves output, raises the content level and checks the live lease.

1. Reserve the envelope, clipping indicators, omission counts and all claimed signal shapes
   first (up to 25). Keep IDs, source identity, level and trust flags. Clip free text at
   UTF-8 boundaries and measure escaped JSON. Test quotes, control characters and multibyte
   input. Preserve the phase 01 rule that **every** claimed signal contributes to trust.
2. Separate cap reporting from scheduling. Chain pressure still constrains writes. Apply
   `is_fold_due` to visible active rows the department can fold at its own scope. Consider
   rules and step examples separately. Exclude unchanged declined sets. Batch-read attachment
   identities and sizes before fetching selected bodies. Prioritize scopes named by signals,
   then break ties with a stable ordering over run ID and scope identity.
3. Admit related metadata, cap rows and fold inputs together. Enforce each registry ceiling
   independently (200 desks and desk caps, 100 steps and step caps, 512 learnings, 128 fold
   skills, 128 labels per step). Reserve space for the actual workflow context, JSON nodes,
   serialized step output and rendered analyst input. The template's 524,288 bytes cover
   more than the gather object. Test the production validator and worker. If a scope cannot
   fit, omit its fold offer and count the omission. Include each selected learning in full,
   required labels and complete existing target instructions. A step with 10 rules and 20
   examples can offer a coherent subset of up to 20 IDs.
4. For a new skill require a free slot and legal owner. For replacement require exclusive
   attachment and the writer's unit and audience checks. On a model-only step compute
   remaining bytes as 4,096 less the total of **other** attachments, capped by the per-skill
   limit. A full-size existing target can shrink. Recheck against the level of the final
   bounded input, including signals, loaded skills, learnings and the managed analyst's own
   input floor. Apply the same external-input rule as `apply_on`. If selection changes,
   recompute the level and eligibility before saving. Keep the writer authoritative.
5. Without claims or surviving candidates return the existing empty outcome before model
   entry. Test three passes with 12 parent and 6 child rules, a saturated unowned layer,
   exhausted classifier headroom and a public candidate with unrelated selected level-6
   context. Expect zero calls. Add positive cases for legal replacement and local pressure.
   Check exact receipt replay and unchanged claims on the same run. Use two controlled run
   IDs with different tie orders to demonstrate different optional selections.

### 5. Persist human declines (2.4)

The template's reject route ends the workflow. Record declines in the successful human
submission transaction. Follow `workflow/decisions.rs::submit_on_typed` past command replay
into `submit_business_on` and its existing `learning_review` eligibility check. Restrict
the write to an authorized, accepted managed review. Use the frozen proposal and the
eligible active-set fingerprint captured when offered. Carry the fingerprint in trusted
pass storage keyed by scope. Keep it out of model-authored fields and editable form data.
Compute it over the full eligible set before clipping so a different page of the same
scope cannot undo a decline.

- On reject decline every frozen fold. On approval subtract the multiset of kept, matching
  folds from the frozen set. The HTML parser omits unchecked rows. JSON can send
  `keep: false`. Use the same proposal matching as `apply.rs::fold_identity` for permitted
  instruction edits. Preserve the separate canonical approval check on the actual write.
- Store company, managed-pass department, typed scope, digest of sorted unique absorbed IDs
  and compatible visible active-set fingerprint. Enforce uniqueness including scope
  variants with missing fields. Keep this independent of pass retention. Command replay
  creates no duplicate. Expiry, stale submission and refused writes create no decline.
- Suppress quiet work on a matching set in gather and refuse the same declined subset in
  unreviewed apply **before** queuing review on a later feedback pass. Test actual
  reproposal, partial approval, explicit reject, concurrent manual change, changed set,
  shared workflow in a second department and an unaffected manual fold. Verify a refused
  fold cannot retire any rows or advance a skill.

## Focused checks

- The step-1 scenarios through the production entry points, with competing-writer tests for a
  fold racing a pin change and a fold racing a pass.
- During implementation run the individual case first. Then run
  `cargo test --locked --offline --lib -- learning_ layer_skill skill_ agent_history run_retention`.
- Run `scripts/lease-budget.sh --offline` if 2.11 changes lock scope. Record the separate
  learning-path measurements from section 1.

## Results

Batch 1 (2.1–2.3, 2.7–2.9 and 2.12) passed [R3](phases/p02/docs/REVIEW.md).
[TASK](phases/p02/docs/TASK.md) records its checks, corrections and evidence gaps.
Commit `1665c97a` contains that implementation.

### Batch 2 baseline

The p01 detached checkout retained both reproductions. Its previously compiled test binary
was run with `TEST_DATABASE_URL` pointing to `openbot_fr16_p02_author_baseline_replay`.
Each replay used an independent filter with `--nocapture --test-threads=1` and exited 0.

- `p02_b2_baseline_inherited_pressure` made three analyst calls on three quiet passes containing
  six owned rules and twelve inherited rules. [Replay](phases/p02/docs/logs/p02-b2-baseline-inherited_pressure-replay.txt)
- `p02_b2_baseline_gather_exceeds` returned a 677,222-byte gather containing 40 fold skills.
  The registered pass then failed before model entry. The completion validator checks the output
  against the 524,288-byte context limit before routing. The replay did not print the persisted
  failure code or JSON node count. [Replay](phases/p02/docs/logs/p02-b2-baseline-gather_exceeds-replay.txt)

### Batch 2 implementation and evidence

- Gather reserves claimed signal identities, clips encoded excerpts, admits whole scopes with
  their cap rows and step metadata, and loads complete instructions for eligible fold targets.
  Scheduled analysis uses owned pressure and selected access levels. The department-chain cap
  still applies to writes. The gather envelope has a 96 KiB ceiling within the workflow context
  budget. Selection varies with the run ID and same-run replay reads the saved receipt.
- Accepted human decisions can persist declines tied to the complete visible active set in the
  trusted gather receipt. The unreviewed apply path checks the same set and absorbed subset.
- Effectiveness is read only for human review, anchored at pass creation with source-channel and
  run permissions checked for each viewer. The five-run sample, matching-scope deduplication
  and late feedback exclusion are covered together.
- Applying a change snapshots its validated source metadata. Run and decision retention keeps
  historical UUIDs and removes live receipts and payloads. Management source projections apply
  current channel visibility and the captured source level. Browser review submissions restore
  source IDs from the frozen proposal by item position.
- Run practice freezes use a set-based insert and compare the same exact deduplicated keys on
  checkpoint replay. The model-only source reads for gather, reviewed and manual folds,
  attachment, skill edit and restore, and ordinary publication and orphan moves use source
  identities checked after the company fence. Blueprint skill edits and provisioning
  publications that enter with an existing transaction use their fenced source reads.

The first focused run passed six database cases, after correcting a fixture call to the
scripted-model API. That run covers the inherited-pressure and oversized-gather reproductions,
decline suppression and a later reproposal, scoped effectiveness, surviving automatic
provenance and mixed practice rows. It preceded the final source and publication changes.
[Focused run](phases/p02/docs/logs/p02-b2-focused-initial.txt)

The updated init migration applied on a fresh UTF-8 PostgreSQL instance owned by this task.
Formatting, patch whitespace, transport, workflow sample and integration boundary checks
passed. The final focused and combined verification gates are tracked below as they finish.

The broader invocation was `CARGO_PROFILE_TEST_DEBUG=0 cargo test --locked --offline --lib --
learning_ layer_skill skill_ agent_history run_retention --test-threads=4` against
`openbot_fr16_p02_author_verify`. It passed 350 cases, ignored four, and found one
outdated phrase assertion in the built-in analyst prompt test. The assertion now checks
the rule that folding requires a marked local scope.
[Broader run](phases/p02/docs/logs/p02-b2-focused-broad.txt)

The broader run exercised the managed pass while a competing draft writer held the company lock.
It confirmed rollback of the stale claim, a fresh gather after the writer committed, and the same
saved result on replay. A separate 104-step workflow exercised the 100-step list limit, matched
every included step to its cap record, and kept the ID of an escaped multibyte signal after
clipping. The statement trigger observed one INSERT per nonempty practice freeze. Both
model-only ambiguous COMMIT cases passed. The PostgreSQL work recorder measured maximum
post-lock work of 264 ms for gather and 106 ms for apply against a 2,000 ms attempt bound in
this run. This measurement is for the changed code. The baseline replays did not collect
lock timings. [Measurements](phases/p02/docs/logs/p02-b2-lease-measurements.txt)

The managed retention cases covered automatic changes, a reviewed edit lowered by a cleared
reviewer, a reviewed retirement and a reviewed fold. A subsequent pass resolved the original
pass's still-claimed feedback before the reviewed retirement test deleted the old tree. The
automatic case separately proved that an outstanding claim still prevents retirement. Source
evidence remained restricted to the low-clearance viewer after the original signal was swept.

The learning and workflow-decision Chromium protocols passed four cases using the generated
router fixtures. The decision browser confirmed the review form posts no hidden source-ID field.
The source-module inventory passed eight cases against the working-tree sources.
[Browser run](phases/p02/docs/logs/p02-b2-browser.txt)

The final focused rerun passed ten cases after correcting the prompt assertion and bounding
optional workflow metadata before the company fence. It included the competing draft writer,
the 104-step fixture, the two original defects, public and saturated fold feasibility, the
human decline and replay, reviewed retirement, and the practice INSERT probe.
[Final focused run](phases/p02/docs/logs/p02-b2-focused-final.txt)

The partial approval replay passed separately. It applied amended instructions for the kept fold,
recorded only the unchecked desk fold, skipped the analyst on the next quiet pass, and admitted
analysis when a manual addition changed the visible source set.
[Partial approval](phases/p02/docs/logs/p02-b2-partial-approval.txt)

SQLx preparation passed against the migrated schema and produced no cache changes.
The first combined invocation used the machine's Node 26 and stalled during plugin tests.
The TLS cases and the plugin and frontend gates passed when rerun with the pinned Node 24.21.0
and npm 11.19.0 plus Homebrew OpenSSL. The pinned invocation is the combined gate of record.

The pinned combined run passed offline compilation, fresh migration and the SQLx metadata check.
Its initial Clippy stage reported four lints. The correction introduced a typed step descriptor
for skill preparation, moved the existing submission lint exemption back to its submit function,
and applied the two local expression fixes. The full Clippy command passed on the corrected
sources. The combined runner continued from the migration and test gates after the corrections.
[Clippy rerun](phases/p02/docs/logs/p02-b2-clippy-recheck.txt)

The original combined test database was initialized with UTF-8 encoding and the C locale.
Two authentication tests requiring Unicode case folding failed there. Both passed in an
isolated rerun on a task-owned database initialized with `en_US.UTF-8`, using the same
source revision and network guard. PostgreSQL returned `Ü` for `lower('Ü')` in the
original locale and `ü` in the rerun.

The combined database stage reported 6,177 passed, four failed and 41 ignored in 3,082 s.
The two authentication cases passed the locale rerun above. The managed-pass registration
case timed out while the run was still running. In an isolated network-guarded invocation
of the same binary against the owned UTF-8 test instance it passed in 9.67 s.
[Managed-pass replay](phases/p02/docs/logs/p02-b2-combined-managed-pass-recheck.txt)

The room-history case expected one omitted-history notice and found two. The combined
binary reproduced it on UTF-8, and a retained test binary from 16 December reproduced the
same assertion. The room-history assertion remains failing. The remaining combined gates
continued after the database stage.
[Room replay](phases/p02/docs/logs/p02-b2-combined-room-history-recheck.txt) ·
[Older binary replay](phases/p02/docs/logs/p02-b2-combined-room-history-older-binary.txt)

All 13 browser fixture producers passed. Chromium reported 55 passes and one failure.
The HTML-injection fixture flagged the desk editor's ordinary lazy chat-mirror GET as an
unexpected request. The Phase 03 candidate recognizes exact lazy routes from the exported
desk markup. The same fixture passed after that correction in 10 s.
[Browser replay](phases/p02/docs/logs/p02-b2-combined-browser-recheck.txt)

Inspection of the older room-history binary's fixture confirmed that turn five omitted
one exchange under the normal 128,000-token limit. The final turn omitted four under its
65,000-token limit. The Phase 03 candidate checks each timeline entry against the
persisted omissions and retains the final turn's budget assertions.
