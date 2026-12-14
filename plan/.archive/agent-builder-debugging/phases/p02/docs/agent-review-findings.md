# Durable Reviewer Findings — Phase `p02` (`agent-builder-debugging`)

---

## ABD-P02-B1-F1

- **ID and context**:
  - Finding ID: `ABD-P02-B1-F1`
  - Date: `2026-12-13`
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), [agent-review-notes.md](agent-review-notes.md) (`ABD-P02-B1-R1`)
  - Batch / stage: `B1` / `batch review`
  - Reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`)
  - Phase ID: `p02`
  - Worktree: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (branch `main`)
  - Reviewed commit / digest: `72906233e222efa00880cb93fe84410e3c025032` / `3323239785830c834907da98149e2242c257e8695f79c390f501930e3433f869`
- **Classification**: Actionable defect | Severity: `medium` | Category: `correctness` (`requirements` / UI copy)
- **Evidence**:
  - Files/lines:
    - `src/application/workflow/run_views.rs:266-267` (`StepView.truncated` doc comment updated to: *"Any of the lists was cut at [`MAX_STEP_ITEMS`] or a tool call payload was cut."*)
    - `src/adapters/persistence/workflow/run_views.rs:583-587, 611` (`tool_calls_cut` sets `StepView.truncated = true` whenever any call has `arguments_truncated || result_truncated`, even when all lists have <= 50 entries)
    - `src/adapters/http/pages/workflow_runs/step.rs:201-206`:
      ```rust
      if step.truncated {
          parts.push(
              r#"<p class="text-xs opacity-70">Some lists here are cut at 50 entries.</p>"#
                  .to_owned(),
          );
      }
      ```
    - `src/adapters/persistence/workflow/run_step_tool_calls_tests.rs:390-442` (`run_step_tool_calls_cuts_oversized_arguments_and_result_in_sql` creates 1 tool call with > 4 KiB arguments/result, observes `view.truncated == true` and `!view.tool_calls.truncated`, and renders `run_step_body`, which emits `"Some lists here are cut at 50 entries."` even though zero lists were cut at 50 entries)
  - Observed vs required behavior:
    - `plan/agent-builder-debugging/02-step-tool-calls.md` §2 requires setting `StepView.truncated` when either the entry bound (`MAX_STEP_ITEMS = 50`) or the per-value payload bound (`4 KiB`) cuts, specifically noting that a 64 KiB blueprint document will hit the prefix bound.
    - Root `AGENTS.md` ("Docs and UI copy state what is enforced", reinforced by `COORDINATION.md` `ABD-PW003 / r1`) requires: *"Documentation, deploy guides and UI text describe behaviour that ships and is enforced. ... When a change alters behaviour, update the copy that describes it in the same change."*
    - Because `step.rs:201-206` was not updated when `StepView.truncated` widened, opening any step with even a single > 4 KiB tool call (and <= 50 items in every list) renders the false statement `"Some lists here are cut at 50 entries."` at the bottom of the step body.
  - Impact: Misleads operators debugging the primary Builder blueprint-document scenario into thinking step lists (model calls, receipts, attempts, tool calls) were truncated at 50 entries when only a single tool call payload was prefixed at 4 KiB.
  - Missing verification / fix direction: Update `step.rs:201-206` so the step footer does not claim lists were cut at 50 entries when only tool call payloads were cut (either distinguish list cuts from payload cuts when rendering the footer while keeping `StepView.truncated == true` for callers, or update the footer copy to accurately cover both list and payload truncation), and add a decisive assertion in `run_step_tool_calls_cuts_oversized_arguments_and_result_in_sql` covering the rendered step footer copy.
- **Instruction lesson**: Observation: existing root `AGENTS.md` guidance ("Docs and UI copy state what is enforced") already specifies updating UI copy in the same change when behavior changes; the doc comment on `StepView.truncated` was updated, but its UI consumer at `step.rs:203` was missed. No new instruction rule needed.
- **Resolution history**:
  - `2026-12-13` (`ABD-P02-B1-R1`): Opened against digest `3323239785830c834907da98149e2242c257e8695f79c390f501930e3433f869`.
  - `2026-12-13` (`ABD-P02-B1-R2`): **Fixed** in digest `4fe81b646c2c61985e85c3ed9270ede194e58838c260f4f2fde6da1362c778b3`. `truncation_footer` in `src/adapters/http/pages/workflow_runs/step.rs:213-238` truthfully distinguishes list-only, payload-only, combined, and cap-ambiguous truncation without falsely asserting lists were cut at 50 entries when only tool call payloads were cut at 4 KiB; `run_step_tool_calls_cuts_oversized_arguments_and_result_in_sql` (`run_step_tool_calls_tests.rs:447-451`) now decisively asserts both the positive payload-cut footer and the absence of `"Some lists here are cut at 50 entries."`. Verified by independent reviewer DB-backed run (`logs/p02-b1-r2-reviewer-lib-tests.txt`, 8 passed).

---

## ABD-P02-B1-F2

- **ID and context**:
  - Finding ID: `ABD-P02-B1-F2`
  - Date: `2026-12-13`
  - Workflow: `implement-neon-reviewed-2-4`
  - Records: [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), [agent-review-notes.md](agent-review-notes.md) (`ABD-P02-B1-R1`)
  - Batch / stage: `B1` / `batch review`
  - Reviewer model/effort: Gemini 4 Neon (High) (`Model: "inherit"`)
  - Phase ID: `p02`
  - Worktree: `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (branch `main`)
  - Reviewed commit / digest: `72906233e222efa00880cb93fe84410e3c025032` / `3323239785830c834907da98149e2242c257e8695f79c390f501930e3433f869`
- **Classification**: Optional suggestion | Severity: `low` | Category: `verification` / `maintainability`
- **Evidence**:
  - `src/adapters/http/pages/workflow_runs/step.rs:219`: `tool_calls_section` hardcodes `"Tool calls cut at 50 entries."` instead of interpolating `MAX_STEP_ITEMS` (unlike `json_text_preview` at line 282, which interpolates `MAX_TOOL_CALL_FIELD_BYTES / 1024`).
  - `src/adapters/persistence/workflow/run_step_tool_calls_tests.rs:340-342`: `run_step_tool_calls_renders_ordered_trail_and_inline_errors` verifies call order on `view.tool_calls.calls` and checks presence via `html.contains(...)` for each tool name, rather than also asserting rendered order (`read_at < plan_at && plan_at < apply_at`) in HTML.
  - Impact: Non-blocking; current behavior is correct (`MAX_STEP_ITEMS == 50`, and `tool_calls_section` renders `trail.calls.iter()` directly in order).
- **Instruction lesson**: Minor polish opportunity; no instruction change supported.
- **Resolution history**:
  - `2026-12-13` (`ABD-P02-B1-R1`): Logged as optional suggestion against digest `3323239785830c834907da98149e2242c257e8695f79c390f501930e3433f869`.
  - `2026-12-13` (`ABD-P02-B1-R2`): **Fixed** in digest `4fe81b646c2c61985e85c3ed9270ede194e58838c260f4f2fde6da1362c778b3`. `tool_calls_section` (`step.rs:243`) now interpolates `MAX_STEP_ITEMS`, and `run_step_tool_calls_renders_ordered_trail_and_inline_errors` (`run_step_tool_calls_tests.rs:340-348`) now asserts HTML chronological order (`read_at < plan_at && plan_at < apply_at`). Verified in `logs/p02-b1-r2-reviewer-lib-tests.txt`.
