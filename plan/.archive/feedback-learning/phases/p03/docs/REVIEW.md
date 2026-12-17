# Review ledger — Phase p03

- **Phase ID:** `p03`
- **Coordination rev pinned:** `3` (`logs/FBL-P03-B1-G1-coord-r3.md`, `logs/FBL-P03-B1-R1-coord-r3.md`)
- **Coordination freshness verified:** `plan/feedback-learning/COORDINATION.md` rev `3` matches `logs/FBL-P03-B1-R1-coord-r3.md` byte-for-byte.

## Rounds

| Round | Type | Verdict | Reviewer (B) | Note ID | Summary |
| --- | --- | --- | --- | --- | --- |
| `FBL-P03-B1-G1 / rev 1` | Architecture Gate | `REVISE` | `ea7dd19b-1680-4939-a359-d9d422461bc9` | `FBL-P03-R1` | 2 P0 lock-ordering deadlocks, 5 P1 correctness/security/UI defects, 1 P2 link/budget adjustment; revise gate design before implementation. |
| `FBL-P03-B1-G1 / rev 2` | Architecture Gate | `PASS` | `ea7dd19b-1680-4939-a359-d9d422461bc9` | `FBL-P03-R2` | All 8 `FBL-P03-R1` findings verified resolved in `TASK.md`; approved to proceed with `FBL-P03-B1` implementation. |
| `FBL-P03-B1-R1` | Implementation Review | `PASS` | `ea7dd19b-1680-4939-a359-d9d422461bc9` | `FBL-P03-R3` | Frozen snapshot `f63c0bbdcb84f6518476de55726685de0dcd055cfd1c8e530adde53f2c5e8de2` and evidence manifest verified; all `03` requirements, `FBL-P03-B1-G1 / rev 2` contracts, and `FBL-P03-D2` lock-fence adjustment verified cleanly; 0 blocking defects. |

## Notes

### `FBL-P03-R1` — Architecture Gate `FBL-P03-B1-G1 / rev 1` (`REVISE`)

- Reviewed `plan/feedback-learning/03-analysis-review-and-auto-apply.md`, `README.md`, `01-learning-records-and-prompt-layers.md`, `TASK.md`, `COORDINATION.md`, and live persistence/application/HTTP code.
- Raised 8 blocking findings (2 P0, 5 P1, 1 P2) covering lock-ordering deadlocks, 90-day retention FK guards, self-capture exclusion, shared-source `handled` exclusion, reviewed-mode caps/multiset/clearance/`move_up` guards, Decision page CSP/Reject/scope-lock/`<pre>` replacement, and schedules link/`max_context_bytes`.

### `FBL-P03-R2` — Architecture Gate `FBL-P03-B1-G1 / rev 2` (`PASS`)

- Verified all 8 `FBL-P03-R1` findings cleanly addressed in `TASK.md` (`rev 2`); cleared `FBL-P03-B1` implementation with 2 non-blocking implementation notes (`limits::MAX_*` constants and `decisions/read.rs` `is_learning_pass` wiring).

### `FBL-P03-R3` — Implementation Review `FBL-P03-B1-R1` (`PASS`)

- **Verified snapshot digest:** `f63c0bbdcb84f6518476de55726685de0dcd055cfd1c8e530adde53f2c5e8de2` (base `2a208483183cabf58229d4edfda9fd271556113f`, exclusions `plan/feedback-learning/COORDINATION.md`, `plan/feedback-learning/phases/p01/docs`, `plan/feedback-learning/phases/p02/docs`, `plan/feedback-learning/phases/p03/docs`) — independently recomputed via `snapshot.sh` and matched byte-for-byte.
- **Verified evidence & coordination:** `check-evidence.py` validated `logs/FBL-P03-B1-R1.evidence.json` (`{"FAIL": 0, "NOT EXERCISED": 1, "PASS": 6}`); `COORDINATION.md` rev `3` matches `logs/FBL-P03-B1-R1-coord-r3.md`.
- **Code audit summary:**
  - **Schema & retention:** `migrations/20260817000000_init_schema.sql` cleanly adds `departments.learning_pass_*` / `learning_analyst_agent_id` / `learning_last_*` columns with `ON DELETE SET NULL` FKs and `departments_learning_pass_schedule_unique`, `workflow_runs.is_learning_pass`, `learning_sources`, `learning_step_receipts`, and widened `learning_signals_author_shape_check`. `storage_retention_eligible.sql` blocks retiring any run tree referenced by `learnings.pass_run_id` or `learnings.decision_id`.
  - **Lock ordering & `FBL-P03-D2`:** `learning_steps/mod.rs::lock_fenced_facts` uses `lease::lock_fence` (`companies FOR NO KEY UPDATE` -> run/execution/job `FOR UPDATE`) directly, avoiding both `FOR SHARE -> FOR NO KEY UPDATE` lock-upgrade deadlocks and `run_as`-revocation crashes; `writes.rs::lock_desk_and_authorize_on` locks `departments FOR UPDATE` before `channels FOR UPDATE`; `learning_steps/apply.rs::acquire_scope_locks_on` acquires `advisory_lock(parent_id)` before `departments (ORDER BY id)` -> `channels (ORDER BY id)` -> `workflow_definitions (ORDER BY id)` with sibling-department inclusion and savepoint retry.
  - **Step contracts, compiler gate & handlers:** `learning.gather` and `learning.apply` wired into `registry/mod.rs`, `families.rs` (literal `max_signals` and `approval_step`), `learning.rs` (`validate_learning_apply_steps` strict dominance gate), `metadata.rs`, `exactness.rs`, `completion.rs`, `actions/failure.rs`, `admission_write.rs` (`LEARNING_PASS_DEADLINE_SECONDS` = 8d + `is_learning_pass`), and `learning_signals.rs` + `decisions/read.rs` (`run_desk_learning_enabled_on` excluding `is_learning_pass`). `apply.rs` enforces DB-verified `workflow_decisions.data->'items'` multiset digests, `limits::MAX_*` caps in both modes, `target.access_level` clearance & `read_ceiling` guards, `move_up` parent suggestions with trimmed 500-char rationale, shared-source `claimed` preservation, and durable execution-scoped receipt replay.
  - **Template, analyst, pass lifecycle, schedules & UI:** `learning-review.yaml` (`max_context_bytes: 524288`), `learning-analyst` library agent, `learning/pass.rs` enabling/disabling & `1h`/`6h`/`24h` interval stored solely in `channel_schedules.interval_seconds`, `schedules.rs` `update`/`delete`/`set_enabled` refusals, `pages/schedules.rs` + `ui_schedules.rs` read-only `?tab=learning` link with no edit form, `pages/learning.rs` status & controls, `learning_steps/review_view.rs` + `pages/workflow_decision.rs` + `forms.rs` + `routes/workflows/decisions.rs` (replacing `<pre>{proposal}</pre>`, visibility-gated sources / `"source restricted"`, unblocked `Reject`, scope-locked `edit`/`retire`/`move_up`, CSP-safe `TextEncoder` validation in `WORKFLOW_RUNS_SCRIPT`, and updated `scripts/tests/workflow-decisions.mjs`).
  - **Tests:** 24 `learning_pass_*` tests (`learning_pass_tests.rs` on `own_database()` + HTTP page/form unit tests) including all 7 real concurrent `tokio::sync::Barrier` races, retention & source-run cascade deletion (`FBL-N003`), worst-case context budget, and `232 passed; 0 failed` overall.
- **Verdict:** **`PASS`** — Phase `p03` cleared for acceptance.

## Findings

### Blocking Defects

*(None.)*

### Optional Suggestions (Non-Blocking)

1. In `src/adapters/persistence/learning/pass.rs:264`, when `reconcile_department_pass_on` runs for an already-enabled pass schedule without changing `interval_seconds` (for example, changing only a desk mode override or swapping the analyst agent), keeping the existing `next_run_at` when `enabled = true` and the interval did not change would avoid pushing the next scheduled pass back by a full interval.
