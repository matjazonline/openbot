# 04 — Versioned skills on every layer

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Part of [feedback-learning](README.md). Batch A can start alongside [02](02-capturing-feedback.md).
Batches B–D need [01](01-learning-records-and-prompt-layers.md)'s prompt section.

## Outcome

Skills become maintained procedures:

- each edit is a stored revision with an author;
- a revision can be compared with another and restored;
- a skill can be attached to a department, a desk or a workflow step, in addition to agents;
- every prepared step records exactly which revisions it had;
- a step whose skills no longer fit inline gets a list and a `read_skill` tool instead.

This is where learnings get folded into in [05](05-folding-and-effectiveness.md). It also replaces
SOP plan 02's guidance inside workflow versions: wording lives in step skills, and structure and
checks stay in the workflow.

## Batch A — Skill revisions

1. **`skill_revisions`** (init migration):
   - `company_id`, `skill_id`, `id`, and `number`, counting up from 1 per skill;
   - `name`, `description`, `instructions`, `files`, `required_tools`, with the same CHECKs as
     `skills` today;
   - `created_by` and an optional `decision_id`;
   - `restored_from_id` and `created_at`.

   Rows never change; a trigger refuses UPDATE. `skills` keeps its identity, slug and unit, and
   gains `current_revision_id`. The text columns move to the revision.
2. **Editing** (company skills page, API, blueprint apply) writes a new revision and moves the
   pointer in one transaction, guarded by the expected current revision. Concurrent edits get a
   conflict.
3. **Restoring** writes a new revision that copies the chosen one, with `restored_from_id`. History
   stays in one line.
4. **Agent publication** (`src/adapters/persistence/agent_publication/capture.rs:195-245`):
   - record `skill_revision_id` in `agent_revision_skills`;
   - build `SkillSnapshot` (`src/application/agent/mod.rs:61`) from that revision, with a new
     `revision_id` field.

   Agent skills keep today's rule: they change when the agent is republished. They are now stored
   once instead of copied.
5. **Library skills** (no company) have one revision each. Copying one into a company creates that
   company's revision 1.

## Batch B — Attaching skills to layers

1. **`layer_skills`:**
   - `company_id`, `id`, `skill_id`;
   - `layer`: `department`, `desk` or `step`, with `department_id`, `channel_id`, or `workflow_id`
     plus `step_key`;
   - `position` 0–7, `created_by`, `created_at`.

   Unique per (layer target, skill), at most 8 per target. Cascades follow the target.
2. **Who receives a layer skill:**
   - department skills: steps on desks of the department and of every department below it;
   - desk skills: steps on that desk;
   - step skills: that step.
3. **Authority.** Attaching and detaching use the same managers as learnings in the same scope (01 B2).
4. **Instructions only.** A layer skill must have no `required_tools`. Attaching such a skill is
   refused with `skill.tools_on_layer`. A revision that adds required tools to a skill attached to
   a layer is refused until it is detached. A layer never gives an agent a tool.
5. **Unit eligibility.** At preparation, a layer skill is included only if its unit is the run desk's
   department or an ancestor; that is the existing resource rule. Otherwise it is withheld, and
   the step record lists it as withheld with `skill.unit_unavailable`. Attaching warns when a
   workflow bound in another department would withhold it.
6. **Floating revisions.** A layer skill uses the skill's current revision when a step is prepared.
   An edit reaches the next prepared step, never one already in progress.
7. **Classifier and `decision.agent` steps** take only step skills, always inline. They have no
   tools to call `read_skill` with. Their step skills total at most 4 KiB, enforced at attach and
   at revision time (`skill.too_large_for_step`).

## Batch C — Inline or on demand

1. **Collect the step's skills:** the agent's own, then layer skills from root to step. When the
   same skill appears twice, keep its most specific place.
2. **Inline** when their instructions total at most `INLINE_SKILL_BYTES` (8 KiB). This is today's
   rendering (`src/application/workflow/agent.rs:617`), with the layer named on each skill.
3. **On demand above that,** for `agent.run` only:
   - the preamble lists `- <name> (<layer>): <description>`;
   - a built-in `read_skill` tool (`AgentBuiltinTool::ReadSkill`) returns a listed skill's
     instructions from the prepared document;
   - it never reads the database, so a replay returns the same text after the skill is edited.

   `read_skill` reads only text the step already holds, so offering it grants nothing. Document it
   in `docs/workflow-language-v1.md` as the one built-in a step receives without the agent's grant.
   Skill files keep their current access path.
4. **Freeze** skill revision IDs and layers in the prepared document. If this lands separately from
   01, bump `PREPARED_AGENT_VERSION` again, with the same SQL readers and fresh-migration proof as 01.

## Batch D — Views

1. **Company skills page** (`src/adapters/http/pages/company_skills.rs`):
   - revision history with author and source (manual, reviewed fold, restore);
   - a diff between any two revisions, reusing the workflow version diff rendering on the decision
     page;
   - restore;
   - where the skill is attached, and which agent revisions pin which revision.
2. **Department workspace, desk settings and workflow page:** attach, order and detach, next to the
   learnings from 01.
3. Rebuild the stylesheet for new classes.

## Focused checks

Database tests use the prefixes `skill_revision_` and `layer_skill_`:

- revisions cannot be updated;
- **two concurrent edits:** one commits and the other gets a conflict;
- restore writes a copy;
- an agent revision pins its skill revision, and editing the skill does not change that agent until
  it is republished;
- a layer skill edit reaches the next prepared step but not a resumed one;
- `required_tools` is refused on layers;
- a skill from another unit is withheld with the code;
- the size bound on classifier step skills;
- the inline threshold on both sides;
- `read_skill` returns the frozen text after the live skill changes;
- duplicates are dropped;
- the prepared format readers on a fresh migration.

Also run the existing `autonomous_agent_storage_skill_` and `unit_resource_skills_` tests, the
agent publication tests, and the browser protocol for the skills page. Run `./scripts/check-css.sh`.

## Acceptance

- Each skill change has an author and a diff, and can be restored.
- A department procedure written once reaches every desk below it, whichever agent answers.
- A run's step record names the exact skill revisions it followed.
- No layer skill changes which tools an agent can use.
