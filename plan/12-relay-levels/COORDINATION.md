# Plan coordination: 12-relay-levels

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

- Authority: /Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/12-relay-levels/COORDINATION.md
- Writer: Antigravity root session `6a21cbca-1662-469c-b4a4-8c64e563e096` (Gemini 4 Neon (High)) in
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1` (branch `plan08_ph1`), workflow `implement-neon-reviewed-2-4`.
- Revision: 3

## Plan-wide instructions

r1 (2026-12-04): Plan 11 is merged and pushed on `main` at `b3904941`, which is the clean starting commit of Plan 12.
All three Plan 12 documents (`README.md`, `01-carried-level.md`, `02-integration-and-final-verification.md`) are already
registered in `NO_BACKWARD_COMPATIBILITY_NOTES` (`src/main.rs:328-330`). User decisions in `plan/12-relay-levels/README.md`
(2026-12-03) are settled: (1) a relayed message carries its level up to `min(sender run's ceiling, request allowance)`;
(2) relays stay one-way (replies on the asked desk stay `ReplyInternal`; relay back is a cycle; ask-and-answer stays
`channel.call`). Phases `p01` and `p02` run sequentially in this worktree; nothing in Plan 12 is committed until `p02`
is accepted and the user explicitly confirms. Pre-existing untracked learning file
`.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md` is preserved untouched.

## Phase directory

| Phase | Owner/session | Worktree | Status | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- | --- |
| p01 | root (`6a21cbca-1662-469c-b4a4-8c64e563e096`) | `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, base `b3904941` | **ACCEPTED** (`12R-P01-B1-R2`, digest `0f860719...`) | `plan/12-relay-levels/phases/p01/docs/TASK.md`, `HANDOFF.md` |
| p02 | root (`6a21cbca-1662-469c-b4a4-8c64e563e096`) | `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, base `b3904941` | **ACCEPTED** (`12R-P02-B1-R1`, digest `2c645825...`) | `plan/12-relay-levels/phases/p02/docs/TASK.md`, `HANDOFF.md` |

## Notices

(none)

## Log

- r1 (2026-12-04): file established; `p01` (carried level on internal relays, batches `01A`–`01D`) registered at base `b3904941`.
- r2 (2026-12-04): `p01` **ACCEPTED** (`12R-P01-D1-R2` PASS, `12R-P01-B1-R2` PASS, verified digest `0f8607192b0102e840bc6a38368f6c8339c8e6fccb8332ff4ed7d6db8ef63651`, 0 open defects); `p02` (integration verification and final full-suite gate) registered.
- r3 (2026-12-04): `p02` **ACCEPTED** (`12R-P02-B1-R1` PASS, verified digest `2c645825437478e321696fca7a051cbbd04f4ec10d779e54f0580aac7c79e032`, 0 actionable defects). Disposable Plan 12 DBs dropped and reviewer subagent terminated. Plan 12 ready for user review and commit confirmation.
