# Reviewer Findings — Phase p01 (`agent-builder-debugging`)

## ABD-P01-B1-F1 — Narrow `shape_hint` desk/binding parent matching to avoid `omitted[*].desk` false positive

- **ID and context:**
  - **Finding ID:** `ABD-P01-B1-F1`
  - **Date:** `2026-12-13`
  - **Workflow:** `implement-neon-reviewed-2-4`
  - **Records:** [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), [agent-review-notes.md](agent-review-notes.md) (`ABD-P01-B1-R1`)
  - **Batch / Stage:** Batch 1 (`p01`) / batch review (`ABD-P01-B1-R1`)
  - **Reviewer model/effort:** `Model: "inherit"` (Gemini 4 Neon (High))
  - **Phase ID / Worktree:** `p01` / `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (branch `main`)
  - **Reviewed artifact:** review base `72906233e222efa00880cb93fe84410e3c025032`, HEAD `72906233e222efa00880cb93fe84410e3c025032`, digest `15570f9475ae03953d4782338a6a727c51306889b43785f40c424297543d1248`
- **Classification:**
  - **Kind:** Optional suggestion (non-blocking)
  - **Severity:** Low
  - **Category:** Correctness
- **Evidence:**
  - **Locations:** `src/application/blueprint/model_format.rs:63-71`, `src/application/blueprint/document/mod.rs:904-973`
  - **Observed vs required behavior:** `shape_hint` matches `[.., "desk"] => Some(DESK_SHAPE)` regardless of the parent segment. In `Blueprint`, `UnitSpec::desk` is a `DeskSpec` object, whereas `Omission` variants (`Omission::AmbiguousBindings`, `Omission::Binding`, `Omission::BindingResources`, `Omission::BindingEscalation`, `Omission::BindingRunAs`, `Omission::Schedules`, `Omission::AmbiguousSchedules`, `Omission::SpentSchedule`, `Omission::CompanyWideSchedule`) carry `desk: ChannelSlug` (a string slug). If a malformed document fails deserialization at `omitted[0].desk` (for example `{"kind": "binding", "desk": 123, ...}`), `shape_hint` appends `DESK_SHAPE` (`desk: {slug, name?, access?, bindings[]}`) even though `omitted[0].desk` expects a string slug.
  - **Impact:** Very low in practice because `omitted` is informational export output ignored by `plan` and `apply`, not authored by Agent Builder, and none of the plan's Builder/desk/binding refusal paths are affected.
  - **Suggested fix (optional):** Require parent `"unit"` or `is_indexed(parent, "units")` for `"desk"` and `desks[i]`, and parent `"desk"` or `is_indexed(parent, "desks")` for `bindings[i]`.
  - **Origin:** Implementation (no gated decision).
- **Instruction lesson:**
  - **Observation:** Suffix-only path matching on a field name (`[.., "desk"]`) overlapped with a sibling type (`Omission::*::desk`) that reuses the same field name with a different type.
  - **Candidate improvement:** No repository instruction change required; existing `src/AGENTS.md` ("Prove 'every' by searching") already covers checking sibling structs when matching field names.
- **Resolution history:**
  - `2026-12-13` (`ABD-P01-B1-R1`): Opened as optional suggestion (non-blocking for PASS on digest `15570f9475ae03953d4782338a6a727c51306889b43785f40c424297543d1248`).
