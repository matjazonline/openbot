# Feedback learning for departments, desks and workflow steps

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome

The feedback people already give becomes lasting practice, scoped to where it applies:

- the company (root department), every department below it, each desk, and each model step of a
  workflow;
- confirmed by a person, or applied automatically where a manager has chosen that and the source
  is trustworthy;
- folded over time into maintained, versioned skills, so the fast layer never piles up.

Today a reviewer's "too formal, and always CC finance on refunds" is stored on one decision and
forgotten. Nothing reaches the next run.

## Decisions (user, 2026-12-11)

1. **Learnings are their own trusted records.** They are not memory and not skills.
   - Memory is evidence the model is told never to obey (`src/application/workflow/agent_memory.rs:10`).
     It is recalled by relevance within a budget, can be skipped, and is never kept per desk
     (`src/application/memory/settings.rs:345`).
   - Skills attach to agents, and one agent works at many desks, so a desk's learning would leak.
   - Learnings are rendered as instructions, the same way the charter is
     (`src/application/workflow/agent_department.rs:2-3`).
2. **Layers.** Company (root) → each department down the chain → desk → workflow step. A desk gets
   the learnings of its department and of every parent department. The agent's own instructions
   and skills stay as they are; an agent has no learnings of its own.
3. **Mode per department, with a per-desk override:** `off`, `review` or `auto`.
4. **Outsider rule.** A change applies automatically only when none of its sources came from a run
   that answers an outside correspondent. Public desks cannot be set to `auto`: they always review.
5. **Agent suggestions are in v1.** A `propose_learning` tool queues a suggestion; it never applies one.
6. **Capture when feedback happens, analyse in batches** (option C below).
7. **Model steps get different layers.** `agent.run` gets every layer plus its own step's learnings.
   `ai.classify` and `decision.agent` get only their own step's rules and corrected examples.
8. **Scope choice.** Desk is the default. A learning is step-scoped only when it is about that
   step's job. The same correction on two steps moves up to the desk, and on two desks to the
   department.
9. **Skills on every layer.** Skills get stored revisions and can be attached to a department, a
   desk or a step. They are loaded on demand once they no longer fit inline, and they never grant
   tools.
10. **Auto mode only ever changes learnings.** Skill revisions and workflow changes are always reviewed.
11. **Caps force folding.** A scope at its cap takes no more learnings until related ones are
    folded into a skill revision or retired.
12. **This plan replaces parts of the SOP plan** (see "Departures from the SOP plan").

## Concepts

| Thing | What it is | Who changes it | How it reaches the model |
| --- | --- | --- | --- |
| Charter | What a department is for | Department managers | Inline, `agent.run` on its desks |
| Learning | One short rule, or for classifiers one corrected example, with its sources | A manager by hand; the analysis pass, reviewed or automatic | Always inline, ordered from root down to step |
| Layer skill | A maintained procedure attached to a department, desk or step | The layer's managers, always reviewed | Inline when small; otherwise listed and read on demand |
| Agent skill | Expertise that follows the agent | The agent's manager, through agent revisions | As above |
| Memory | Facts and history | Agents, capture | Untrusted recall block; also input to the analysis |

What each model step receives, from least to most specific:

| Step | Root → department chain | Desk | Its own step | Skills |
| --- | --- | --- | --- | --- |
| `agent.run` | learnings, layer skills | learnings, layer skills | learnings, step skills | plus the agent's own |
| `ai.classify`, `decision.agent` | – | – | rules, corrected examples, step skills (inline) | none |

## How the loop works

```text
feedback happens ──► signal row (same transaction, no model call)
  · decision feedback / "teach" mark       (decision submission)
  · propose_learning                        (agent tool, queues only)
  · run failure                             (run settlement)

scheduled pass per department (learning-review template, on the department's own desk)
  learning.gather   claim pending signals the run may read; nothing new → end, no model call
  decision.agent    propose add / edit / retire / move up / fold into a skill
  learning.apply    apply what auto mode allows; return the rest as needs_review
  decision.human    lead and reviewer roles; edit, keep or drop each item
  learning.apply    apply exactly the approved items

next preparation of a model step on that desk ──► rendered practices, frozen with the step
```

### Why option C: capture when feedback happens, analyse in batches

| | A. Analysis step at the end of every run | B. Scheduled batch only | **C. Capture at feedback + batch analysis** |
| --- | --- | --- | --- |
| Model cost | One call per run; most find nothing | One call per department per pass | Calls only when there are new signals |
| Time until a learning applies | Next run | Up to the schedule interval | Up to the department's interval (1, 6 or 24 hours; default 1 hour) |
| Context the analysis has | The whole run | Re-reads stored records; misses in-run detail | In-run detail kept by `propose_learning` and the teach mark |
| Tells a one-off from a pattern | No | Yes | Yes |
| Merges duplicates | No; parallel runs propose the same thing | Yes | Yes |
| Effect on the business run | Inside its budget, level and failure path | None | One insert |
| Per-desk setup | Every workflow needs the step | None | None |
| Safe for auto mode | Weak: may add contradicting rules | Good | Good, with the reviewer's intent recorded |
| Reviewer load | One decision per run | One per batch | One per batch |

## What is reused

| Building block | Where | Used for |
| --- | --- | --- |
| Department framing in the preparation | `candidate_on`, `src/adapters/persistence/workflow/agent_history/preparation.rs:233`; `preamble`, `src/application/workflow/agent.rs:601` | Loading and rendering learnings and layer skills |
| Frozen preparation | `PREPARED_AGENT_VERSION`, `agent.rs:29`; restore in `agent_history/frozen.rs:63`; SQL reader `agent_history_preparation_valid` (init migration) | Learnings apply only to steps prepared after they become active; replay restores exactly what the step had |
| Content levels | `raise_content_level_on`, `src/adapters/persistence/workflow/knowledge.rs:411` | Reading a learning raises the run's level |
| Outsider predicate | `answers_external_on`, `src/adapters/persistence/workflow/channel_call_target.rs:716` | The outsider rule, through one shared function |
| Decisions | `SubmitDecision`, `src/application/workflow/decisions.rs:56`; `submit_decision`, `src/adapters/persistence/workflow/decisions.rs:32`; decision page `src/adapters/http/pages/workflow_decision/` | Capture point, teach mark, and the review step with editable data |
| Role reviewers | `decision.human` with `lead`/`reviewer` and `reviewers_follow_role` (`docs/workflow-language-v1.md:124,482`) | Who confirms |
| Templates and scheduled bindings | `src/application/workflow/templates/`, schedule materializer | The analysis pass as an ordinary workflow |
| Step registry | `src/application/workflow/registry/mod.rs` | `learning.gather`, `learning.apply` |
| Built-in agent tools | `AgentBuiltinTool`, `src/domain/entities/agent_capability.rs:77`; the memory tools' replay pattern | `propose_learning`, `read_skill` |
| Unit and workflow authority | `manages_unit`, `src/application/ports/administration.rs:84`; `ManagementTarget::Definition` | Who may set modes, review and apply |
| Skills | `skills` table; agent publication capture, `src/adapters/persistence/agent_publication/capture.rs:195` | Get stored revisions and layer attachments |
| Attention | Decisions already appear for their reviewers | No new attention kind |
| Department spend caps | Existing admission | Bound analysis cost |

## What changes in existing building blocks

- **Model step preparation** gains a practices section for every model step, not only `agent.run`.
  The prepared format version goes up, together with its SQL readers.
- **Decision submission** gains an optional teach mark. A submission with feedback or a teach mark,
  on a desk with learning on, writes a signal in the same transaction.
- **Skills** get revisions. Agent publication records which skill revision it took, instead of
  copying the live text.
- **Skill rendering** stays inline while a step's skills fit 8 KiB. Above that, all of them are
  listed and read on demand.
- **Workflow publication** shows step learnings and step skills whose step a new version removes,
  and lets the publisher move or retire them.

## Departures from the SOP plan

[`plan/standard-operating-procedures`](../../standard-operating-procedures/README.md) remains the plan
for evidence, verification, coordination and flow. This plan replaces:

- **02 job guidance inside the workflow version → step skills.** Wording changes no longer need a
  new workflow version. Required evidence and checks stay in the workflow, where the compiler
  enforces them. Rule of thumb: structure lives in the workflow version, guidance lives in skills.
- **06 debriefs and improvement backlog → this loop.** The backlog is the queue of pending
  proposals. A debrief, if added later, is one more signal kind.
- **07 experiments** apply only to structural workflow changes. For guidance, skill revisions,
  rollback and the effectiveness check in [05](05-folding-and-effectiveness.md) cover it.

Kept from the SOP plan: an agent never publishes or activates its own change, and feedback never
reopens or changes the run it came from.

## Security and access rules

1. A learning reaches a prompt only from an active record whose authority is one of:
   - a manager of its scope, added by hand;
   - a reviewer who manages its scope and approved exactly that item;
   - auto mode set by a manager of its scope, with no outsider-influenced source.
2. Agents never apply anything. The model's output and `propose_learning` are proposals.
   `learning.apply` checks authority, mode and sources in its own transaction.
3. A learning carries at least the highest access level of its sources.
   - It is rendered only into steps whose read ceiling allows it, and rendering raises the run's
     content level.
   - Only a reviewer cleared for the original level may lower it.
   - Viewers below its level see a placeholder.
4. The outsider rule uses one shared predicate, extracted from `answers_external_on`. Public desks
   never auto-apply.
5. Feedback never changes its source run. Practices are frozen into each step's preparation.
6. Skills attached to a layer carry no `required_tools` and grant nothing.
7. Mode and authority are re-read in the transaction that applies a change.

## Phases

| # | File | Outcome | Depends on |
| --- | --- | --- | --- |
| 01 | [01-learning-records-and-prompt-layers.md](01-learning-records-and-prompt-layers.md) | Learnings stored, managed by hand, rendered per layer into every model step, frozen and level-checked | – |
| 02 | [02-capturing-feedback.md](02-capturing-feedback.md) | Signals from decision feedback, the teach mark, `propose_learning` and run failures | 01 |
| 03 | [03-analysis-review-and-auto-apply.md](03-analysis-review-and-auto-apply.md) | Scheduled pass per department, review decision, auto mode with the outsider rule | 02 |
| 04 | [04-versioned-skills-on-every-layer.md](04-versioned-skills-on-every-layer.md) | Skill revisions, skills on departments, desks and steps, on-demand loading | 01 (prompt section) |
| 05 | [05-folding-and-effectiveness.md](05-folding-and-effectiveness.md) | Caps force folds into skill revisions; effectiveness and orphaned-step handling | 03, 04 |
| 06 | [06-integration-and-release.md](06-integration-and-release.md) | End-to-end journeys, docs, full gate | all |

04A (skill revisions) can start alongside 02. 04B–C need 01's prompt section.

**Integration owner.** One owner holds these, and other tracks propose changes through them:
- the init migration, `.sqlx/`, `PREPARED_AGENT_VERSION` and its SQL readers;
- the step registry, route registration and shared CSS.

01 and 04 both change the prepared format. If they are in flight together, land one version bump.

## Not in scope

- Rooms. They take no department grants, so they get no learnings in v1.
- Learnings for agents.
- Changes to memory.
- Automatic publication of workflow versions, and automatic creation of workflow drafts.
- Pilot groups of runs on competing versions (SOP 07) for guidance changes.
- Checking a change against company evals before it auto-applies. That is possible later through
  the sandbox and eval plans.
- Sharing learnings between companies.
- Carrying learnings and layer-skill attachments in blueprint documents and sandbox clones. That
  is a follow-up; until then a clone starts without them.

## Verification

Each phase lists focused checks with a nonzero test count, using the pattern:

```sh
createdb open_bots_learning
SQLX_OFFLINE=true TEST_DATABASE_URL="postgres://$(whoami)@localhost:5432/open_bots_learning" \
  cargo test --locked --offline --lib -- <prefix>
dropdb open_bots_learning
cargo sqlx prepare --check -- --all-targets
```

Run `./scripts/check-css.sh` after view changes. New Tailwind classes need the stylesheet rebuilt
before browser tests see them.

After 06, run the full gate once:

```sh
./scripts/check.sh
./scripts/stack-budget.sh
```

`check.sh` covers formatting, clippy, offline compilation, migrations, `cargo sqlx prepare --check`
and the database-backed suite. Record each command and its result in the phase file that finishes
the work. Name any check that could not run, and do not report full verification without it.
