# Plan coordination: feedback-learning

- Authority: `/Users/mac02/dev/openbot/plan/feedback-learning/COORDINATION.md`
- Writer: Root session `ddae2b0c-4a52-4aee-b854-8f0a7c58a613` (worktree `/Users/mac02/dev/openbot`, branch `main`)
- Revision: 4

## Plan-wide instructions

- `FBL-I001 / r1`: **No backward compatibility.** Edit `migrations/20260817000000_init_schema.sql` in place, reset local/test databases when schema changes, and regenerate `.sqlx/` metadata with `cargo sqlx prepare -- --all-targets`. All 7 files under `plan/feedback-learning/` are listed in `NO_BACKWARD_COMPATIBILITY_NOTES` in `src/main.rs`.
- `FBL-I002 / r1`: **Sequential phase execution (p01–p06) in `/Users/mac02/dev/openbot` on `main`.** User authorized all six phases sequentially with Reviewer (B) reset and `agy usage --json` re-check at every phase boundary. Each phase accepts in-phase before the next phase builds on it.
- `FBL-I003 / r1`: **Single integration owner for shared surfaces.** Because phases run sequentially in one workspace, each phase updates the init migration, `.sqlx/`, `PREPARED_AGENT_VERSION` and its SQL readers (`agent_history_preparation_valid`, `agent_history_checkpoint_matches`), step registry, route registration, and shared CSS cleanly before advancing.

## Phase directory

| Phase | Status | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- | --- |
| `p01` | `accepted` (digest `40c8a19173b3975df3651e7f4f4af5f7032d6deefda81d76a100db93dc1a94a0`) | `ddae2b0c-4a52-4aee-b854-8f0a7c58a613` | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p01/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p01/docs/HANDOFF.md` |
| `p02` | `accepted` (digest `f9e61722a8840c1802d2867285cf215b0b23de50492e3aa7f80f2241a45659c1`) | `ddae2b0c-4a52-4aee-b854-8f0a7c58a613` | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p02/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p02/docs/HANDOFF.md` |
| `p03` | `accepted` (digest `f63c0bbdcb84f6518476de55726685de0dcd055cfd1c8e530adde53f2c5e8de2`) | `ddae2b0c-4a52-4aee-b854-8f0a7c58a613` | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p03/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p03/docs/HANDOFF.md` |
| `p04` | `in_progress` | `ddae2b0c-4a52-4aee-b854-8f0a7c58a613` | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p04/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/feedback-learning/phases/p04/docs/HANDOFF.md` |

## Cross-phase notices

- `FBL-N001` (`p01` -> `p02`–`p06`): `PREPARED_AGENT_VERSION` is now `10` (all 5 strict readers updated, including `ModelOnly` in `checkpoint.rs:record_on` and SQL JSONB validators). `LearningPersistence` / `LearningUseCases` (`src/application/learning/mod.rs`), `public.learning_mode_effective(company_id, channel_id)`, non-locking MVCC `management::authorize_target_read_on`, and `LearningOwnerScope` are established in `p01`.
- `FBL-N002` (`p01` -> `p02`–`p06`): `node_modules/` is not installed in `/Users/mac02/dev/openbot`, so `tailwindcss` CLI (`generated_css_is_current`) is unavailable locally. Every phase adding HTML markup MUST restrict Tailwind/daisyUI classes to those already compiled in `assets/app.css` and verify 0 missing classes via static audit (explicitly marking the CLI check `NOT EXERCISED` in the evidence manifest).
- `FBL-N003` (`p02` -> `p03`–`p06`): `public.learning_signals` uses `public.valid_learning_signal_author(author jsonb)` (`actor_type IN ('user','agent','system')`), `departments.learning_signals_dropped` tracks cap drops (to be reset when a Phase `p03` analysis pass gathers), `external_audience::answers_external_on` is the shared message-audience helper, and `storage_retention_eligible.sql` blocks retiring any pass run while it holds `state = 'claimed'` signals. (Source-run cascade deletion assertion verified in `p03`.)
- `FBL-N004` (`p03` -> `p04`–`p06`): Step catalogue is now `workflow-catalogue-v1.13` (`TYPES` = 30 with `learning.gather` and `learning.apply`; `TemplateCatalogue::shipped` has 5 templates including `LEARNING_REVIEW = "learning-review"`). Global lock-order DAG for learning handlers: `lease::lock_fence` (`companies FOR NO KEY UPDATE` -> run/execution/job locks, never `users FOR SHARE` or `FOR SHARE -> FOR NO KEY UPDATE` upgrade) -> optional `pg_advisory_xact_lock('learning_signals:' || company || ':' || parent_id)` -> `departments ORDER BY id` -> `channels ORDER BY id` -> `workflow_definitions ORDER BY id`. `workflow_runs.is_learning_pass` guards self-capture and `teach_options`; `storage_retention_eligible.sql` protects runs referenced by `learnings.pass_run_id` or `learnings.decision_id`. Non-blocking `p03` suggestion: preserve existing `next_run_at` in `pass.rs:264` when `reconcile_department_pass_on` runs without changing `interval_seconds`.
