# Feedback learning

Feedback that people already give on a desk's work becomes lasting practice: short rules and
corrected classifier examples that the next model step on that desk follows. Learnings are kept per
layer (the company's root department, each department below it, each desk, and each model step of
a workflow) and are folded over time into versioned skills.

## Learnings, signals and layer skills

| Thing | What it is | Who changes it |
| --- | --- | --- |
| **Learning** | One short imperative rule (at most 512 bytes), or for `ai.classify` and `decision.agent` steps one corrected example with its label, on one layer | A manager of the layer by hand; the department's analysis pass, automatically or after review |
| **Signal** | A queued piece of feedback: decision feedback or a teach mark, an agent's `propose_learning` suggestion, or a run failure | Written when the feedback happens, in the same transaction, without a model call |
| **Layer skill** | A maintained, versioned procedure attached to a department, a desk or a workflow step | The layer's managers; skill revisions are always reviewed, never written by auto mode |

Learnings are trusted instructions, rendered the way a department charter is. They are not memory
(memory is recalled evidence the model is told not to obey) and not agent skills (an agent works
at many desks, so a desk's practice would follow it elsewhere).

### What each model step receives

| Step | Root and department chain | Desk | Its own step | Skills |
| --- | --- | --- | --- | --- |
| `agent.run` | learnings, layer skills | learnings, layer skills | learnings, step skills | plus the agent's own skills |
| `ai.classify`, `decision.agent` | none | none | rules, corrected examples, step skills (inline) | none |

Learnings render from the root down to the step: the root department's first, then each department
down to the desk's own, then the desk's, then the step's. A learning reaches only model steps that
are prepared after it becomes active. Each step freezes the practices it was prepared with, so a
resumed or replayed step keeps exactly the text it had, even if a learning is later retired or a
skill restored. Every run records the learnings and skill revisions each step followed
(`run_practices`); the run's step view and each learning's "recent use" read from that record.

## Modes and the outsider rule

Each department has a learning mode, and each desk may override its department's mode:

- **off**: no signals are captured on the desk and `propose_learning` is not offered.
- **review**: the analysis pass proposes changes. A department manager approves, edits or skips
  each item before the pass applies anything. Only a manager's approval dismisses feedback.
- **auto**: the pass applies a change itself when all of these hold, and sends it to review
  otherwise:
  - the layer's mode is `auto` (for a step learning, every desk with an active binding of that
    workflow must be `auto`);
  - every signal claimed by the pass is internal, including signals the analyst did not cite;
  - the change's level covers the complete analysis input and the pass's `run_as` person has
    sufficient clearance and manages the layer;
  - the change does not retire a learning;
  - the change stays within the layer's cap.

Public desks cannot be set to `auto`; their feedback is always reviewed. Auto mode only ever
changes learnings: folds into skill revisions are always reviewed.

The mode controls capture and analysis only. Active learnings keep applying whatever the mode is;
retire a learning to stop it.

## Where feedback comes from

- **Decision feedback and the teach mark.** On a desk whose mode is not `off`, a decision submitted
  with feedback writes a signal. The decision form's "Teach this desk" fieldset adds a scope
  (desk, department or one model step) and, for a classifier or `decision.agent` step, the label
  the step should have chosen. Learning-review decisions themselves never capture signals.
- **`propose_learning`.** An agent with that tool bound may queue a suggestion during an
  `agent.run` on a desk whose mode is not `off`, at most 3 per run. It queues only; nothing is
  applied until the pass and its policy or reviewers allow it. See
  [agent authoring](agent-authoring.md#feedback-learning-tools-and-skills).
- **Run failures.** A root run that fails writes a `run_failure` signal.

Each department holds at most 500 queued or claimed signals, including at most 250 influenced
by outsiders. A claim keeps its place in the capacity count until the pass settles it.
Feedback beyond either limit is dropped and counted in the department's Learning section. The
decision form and suggestion tool report when a queue limit prevents capture. Signals from runs
whose content level is inexact carry at least the producing run's read ceiling.

## Caps, the chain cap and folding

| Layer | Cap |
| --- | --- |
| Department rules | 12 |
| Rules from the root down a desk's department chain | 24 (the chain cap) |
| Desk rules | 20 |
| Step rules | 10 |
| Step examples | 20 |

A layer at its cap takes no more learnings, from a manager or from a pass, until related ones are
folded or retired; the add is refused with `learning.cap_reached` (`learning.chain_cap_reached` for
the chain cap). From 75% of a cap the layer is "fold due": the pass is asked to propose a fold even
when there are no new signals.

A **fold** absorbs 1 to 20 active learnings of one layer into a new or existing skill attached to
that layer, writing one skill revision of at most 16 KiB and retiring the absorbed learnings as
`folded`. A pass proposes at most 2 folds, and folds always go to review. A manager can also fold
by hand from the Learning section. The next step prepared on that layer lists the skill revision
instead of the absorbed learnings.

The skill page shows revision history in pages of 32 and loads the two revisions selected for a
comparison. The comparison includes the slug, name, description, required tools, level, instructions
and file hashes. Restoring writes a new revision with the selected revision's slug and content.
An agent keeps its published pin until it is republished.

## Levels

A learning carries an access level, at least the highest level of its sources. It is rendered only
into steps whose read ceiling allows it, and rendering it raises the run's content level to the
learning's level. A pass claims only signals at or below its own read ceiling. People below a
learning's level see a placeholder instead of its text, and only a reviewer cleared for the
sources' level may approve a lower level.

A folded skill keeps the highest level of the text it absorbs. A reviewed model fold also covers
the inputs available to the analyst. When the target skill has other attachments, the fold
replaces the attachment at the selected scope with a new skill. Restricted folds require a
destination outside public desk reach. Skill history and preparation apply the viewer's or
step's clearance to the selected revision.

## Enabling a pass

Setting a department's or one of its desks' mode away from `off` (on the department's Learning
section, or the Learning card in the desk's settings) configures the department's analysis pass:

- **Analyst agent**: a company copy of the library `learning-analyst` agent by default, created on
  first use; another company agent with a keyed model connection can be chosen instead.
- **Interval**: 1 hour (the default), 6 hours or 24 hours. Any other value is refused with
  `learning.interval_unsupported`. The interval lives on the pass's schedule; the schedules page
  lists it and links back to the Learning section, which is the only place to change it.
- **`run_as`**: the manager who last turned learning on, changed a learning mode in the department
  while learning stayed on, or changed the pass settings. The pass reads and applies only what that
  person may, so such a change by a manager with a lower level narrows what later passes see.

The pass is the `learning-review` workflow template, bound on the department's own desk (the root department has none: the desk being
turned on, else its earliest non-public desk). When every
mode in the department is `off`, its schedule is disabled and the binding goes inactive. Pass runs
count against the department's spend cap. Only a root run using the department's registered
binding and provisioned workflow version can gather or apply feedback. The workflow is provisioned
by department settings and is unavailable for copying from the library.

Each pass claims up to 25 pending signals, asks the analyst for changes (add, edit, retire, move up
to the parent department, or fold), applies what policy allows, and parks the rest for review. A
pass with no new signals and nothing fold-due ends without any model call.

## Reading the status

The department's Learning section shows:

- the mode, the analyst agent and the interval with the next pass time;
- the last pass: when it ran, its outcome, how many changes it applied, and a link to its review
  decision;
- **Skipped above level**: pending signals above the pass's read ceiling. They mean the pass runs as
  someone cleared too low; enable it again as a manager cleared for them.
- **Dropped signals**: feedback lost to the pending cap, or to a review that expired twice.
- active and retired learnings, with recent use, and the desks of the department.

A failed pass appears with the other failed runs in the attention list.

## Turning it off and retiring learnings

Set the department's and its desks' modes to `off` to stop capture and analysis. To stop a
learning from applying, retire it from its layer (department, desk, or the workflow's Learnings
panel); a retired learning stays listed with who retired it and why. Retirement approved
through a pass records the reviewer, the pass run, and the reviewed-pass reason. When a new workflow version
removes a model step, the publish view lists that step's learnings and skills and lets the
publisher move them to another step or retire them; the workflow's Learnings panel offers the same
for steps already removed.
