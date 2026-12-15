# Plan coordination: feedback-learning

- Authority: `/Users/mac02/dev/openbot/plan/feedback-learning/COORDINATION.md`
- Writer: Root session `ddae2b0c-4a52-4aee-b854-8f0a7c58a613` (worktree `/Users/mac02/dev/openbot`, branch `main`)
- Revision: 1

## Plan-wide instructions

- `FBL-I001 / r1`: **No backward compatibility.** Edit `migrations/20260817000000_init_schema.sql` in place, reset local/test databases when schema changes, and regenerate `.sqlx/` metadata with `cargo sqlx prepare -- --all-targets`. All 7 files under `plan/feedback-learning/` are listed in `NO_BACKWARD_COMPATIBILITY_NOTES` in `src/main.rs`.
- `FBL-I002 / r1`: **Sequential phase execution (p01–p06) in `/Users/mac02/dev/openbot` on `main`.** User authorized all six phases sequentially with Reviewer (B) reset and `agy usage --json` re-check at every phase boundary. Each phase accepts in-phase before the next phase builds on it.
- `FBL-I003 / r1`: **Single integration owner for shared surfaces.** Because phases run sequentially in one workspace, each phase updates the init migration, `.sqlx/`, `PREPARED_AGENT_VERSION` and its SQL readers (`agent_history_preparation_valid`, `agent_history_checkpoint_matches`), step registry, route registration, and shared CSS cleanly before advancing.

## Phase directory

| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| `p01` | `ddae2b0c-4a52-4aee-b854-8f0a7c58a613` | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p01/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p01/docs/HANDOFF.md` |

## Cross-phase notices

None.
