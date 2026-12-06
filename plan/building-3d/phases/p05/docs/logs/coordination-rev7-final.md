# Plan coordination: building-3d

- Authority: `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/building-3d/COORDINATION.md`
- Writer: Root of session `607e9a` (Claude Code, Opus 5.5 / xhigh), worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`
- Revision: 7
- Writer handoff (rev 6, 2026-12-05): previous writer Root `fa45b38a-208d-45e5-b0e5-abe4ae4c8405` finished `p01`–`p04` (final status below) and is not a live session (`ListAgents`, 2026-12-05). Session `607e9a` takes the writer role to register `p05`; revisions 1–5 are preserved unchanged.

## Plan-wide instructions

- **B3D-G01 / r1**: All four batches (`p01`–`p04`) are authorized to run sequentially in worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1` (branch `plan08_ph1`) under `implement-neon-reviewed-2-4`. Root acts as Author (A) on Gemini 4 Neon (High); Reviewer (B) runs on Gemini 4 Neon (High) via `Model: "inherit"` and is killed/reset at every phase boundary.
- **B3D-G02 / r1**: Preserve pre-existing untracked directory `.claude/skills/new-test-server/` untouched across all phases.
- **B3D-G03 / r1**: No backward compatibility; no new schema migrations or layout tables; reuse existing `DepartmentWorkspace`, `InspectionContext`, `live_updates.rs`, and `CSP` unchanged unless explicitly gated.
- **B3D-G04 / r1** (rev 6): Batch `p05` (`plan/building-3d/05-review-fixes.md`) is authorized by the user (2026-12-05) in the same worktree and branch under `implement-opus-reviewed-2_4`. Root acts as Author (A) on Opus 5.5 / xhigh; Reviewer (B) runs on Fable / medium. `p05` changes `live_updates.rs` and `DepartmentWorkspace` only under its architecture gate (B3D-G03). Satisfying B3D-G02, `p05` returns `.claude/skills/new-test-server/` to untracked (it was found staged).
- **B3D-G04 / r2** (rev 7, supersedes r1's reviewer setting only): Fable / medium hit its account limit (resets 2026-12-09 20:00 Europe/Berlin) before reviewing anything. The user authorized Reviewer (B) on Opus 5.5 / xhigh in a fresh context for `p05`. Everything else in r1 stands.

## Phase directory

| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| p01 | Root `fa45b38a-208d-45e5-b0e5-abe4ae4c8405` | `/Users/mac02/orca/workspaces/openbot/plan08_ph1` | `plan/building-3d/phases/p01/docs/TASK.md`, `plan/building-3d/phases/p01/docs/HANDOFF.md` (`accepted in phase`, `B3D-P01-B1-R2`, `44e75211...`) |
| p02 | Root `fa45b38a-208d-45e5-b0e5-abe4ae4c8405` | `/Users/mac02/orca/workspaces/openbot/plan08_ph1` | `plan/building-3d/phases/p02/docs/TASK.md`, `plan/building-3d/phases/p02/docs/HANDOFF.md` (`accepted in phase`, `B3D-P02-B1-R2`, `31d122c1...`) |
| p03 | Root `fa45b38a-208d-45e5-b0e5-abe4ae4c8405` | `/Users/mac02/orca/workspaces/openbot/plan08_ph1` | `plan/building-3d/phases/p03/docs/TASK.md`, `plan/building-3d/phases/p03/docs/HANDOFF.md` (`accepted in phase`, `B3D-P03-B1-R2`, `5bce1fb1...`) |
| p04 | Root `fa45b38a-208d-45e5-b0e5-abe4ae4c8405` | `/Users/mac02/orca/workspaces/openbot/plan08_ph1` | `plan/building-3d/phases/p04/docs/TASK.md`, `plan/building-3d/phases/p04/docs/HANDOFF.md` (`accepted in phase`, `B3D-P04-B1-R2`, `78a164c3...`) |
| p05 | Root session `607e9a` | `/Users/mac02/orca/workspaces/openbot/plan08_ph1` | `plan/building-3d/phases/p05/docs/TASK.md`, `plan/building-3d/phases/p05/docs/HANDOFF.md` (in progress) |

## Cross-phase notices

- **B3D-P02-B1-R2-S1**: Resolved in `p03`.
- **Final status**: All four phases (`p01`–`p04`) are `accepted in phase` on final artifact `78a164c31af447e454c2ed2637945b4cb5792309cc9ad234ff75a3db65f1a9fd`. External production HTTP/2 measurement (`04B`) remains `NOT EXERCISED` pending a real production hostname.
