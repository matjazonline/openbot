# 04 — Teach-by-Watching Skill Recorder

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Allow non-technical business operators to demonstrate a repeatable multi-step task directly on a
bot computer's screen (**Teach a task**) while OpenBots records structured, secret-safe step traces
and synthesizes an editable **Draft Skill** or **Draft Workflow Procedure** routed through
OpenBots' existing review and publication gates.

Depends on [02 — Browser, shell, and file workflow steps](02-browser-shell-and-file-workflow-steps.md),
[03 — Live viewer and human takeover gates](03-live-viewer-and-human-takeover-gates.md),
`src/domain/entities/skill.rs`, and [plan/.archive/builder-workflow](../.archive/builder-workflow/README.md).

## Batch 04A — Opt-in demonstration recording with `Protected Input` masking

Create `src/application/sandbox/recorder.rs` and extend the in-sandbox browser/shell daemon:

- **Bounded recording session (`sandbox_teaching_sessions`):**
  - Started explicitly by an authorized operator holding the `Take control` lease (Step 03A) with a
    short goal statement (e.g., *"Export weekly unpaid invoices from Vendor Portal and save CSV"*).
  - Hard caps: max duration (15 min), max captured events (200), max keyframe screenshots (25,
    stored in `ObjectStore` scoped to the company/department).
  - Records high-level semantic actions (navigated origin/path, accessible element role + label +
    selector hints, non-secret form labels, shell commands executed, downloaded filenames) rather
    than raw mouse pixel coordinates, making resulting skills resilient to minor UI layout shifts.
- **`Protected Input` privacy guarantee:**
  - The viewer toolbar provides a prominent **Protected Input** toggle (plus automatic detection on
    `<input type="password">` and `autocomplete="current-password|one-time-code|cc-*"` fields).
  - While Protected Input is active, keystrokes are **dropped before leaving the sandbox browser**
    and replaced with a single semantic placeholder (`<protected_input field="Password"
    origin="https://portal.vendor.com" suggest_vault_slot="true">`); screenshots during protected
    input are suppressed.

**Focused checks:** `teach_recorder_` unit and integration tests confirming:
- Semantic DOM/command traces stay within event/size bounds.
- Typing into a password field or with **Protected Input** enabled produces zero plaintext
  characters in `sandbox_teaching_sessions`, traces, or screenshots.

## Batch 04B — Draft skill & procedure synthesis through existing review gates

Reuse Rig (`agent.run` with strict `output_schema`), `skill_library`, and `plan/builder-workflow`:

- **Structured synthesis (`Stop teaching`):**
  - Feeds the bounded, redacted demonstration trace into a dedicated synthesis job producing a
    structured **Draft Skill** (`name`, `when_to_use`, numbered human-readable steps, expected
    verification checks, suggested `requires_approval` pause points, and any required vault login
    slots) — plus an optional deterministic workflow draft if the operator chooses "Convert to
    workflow".
- **Mandatory human review before activation (zero silent self-modification):**
  - Posts a **Draft Skill** review card in the UI (and routes draft procedures through
    `plan/builder-workflow`'s paused-binding / review-decision gate).
  - Operators can **Edit**, **Test once** (single supervised dry run in the sandbox), **Save to
    Skills** (`src/adapters/http/routes/skill_library.rs`), or **Add to Schedule** (reusing
    existing channel schedules).

**Focused checks:** `teach_synthesis_` database-backed tests with a scripted model fixture
confirming:
- Synthesized draft skill saves cleanly to `skill_library` only after explicit human confirmation.
- Generated draft never activates a live workflow binding or schedule automatically without review.
