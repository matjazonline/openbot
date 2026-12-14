# Plan coordination: fix-connections

- Authority: /Users/mac02/dev/openbot/plan/fix-connections/COORDINATION.md
- Writer: root session `9b64306d-15ae-418f-81ca-6bb20e0656e9` (Gemini 4 Neon (High), root = Author A), worktree `/Users/mac02/dev/openbot` (branch `main`, start commit `72906233e222efa00880cb93fe84410e3c025032`)
- Revision: 4

No backward compatibility: schema or payload changes edit `migrations/20260817000000_init_schema.sql` in place and reset the database instead of migrating (see `AGENTS.md`).

## Plan-wide instructions

- **FXC-I1 / r1**: Requirements are the three plans in `/Users/mac02/dev/openbot/plan/fix-connections/`:
  - `p01`: `01-chat-approval-cards-and-agent-replies.md`
  - `p02`: `02-gateway-bridges-mcp-directory-and-connect-cards.md`
  - `p03`: `03-change-watcher-skip-items.md`
  Phases run sequentially in `/Users/mac02/dev/openbot` in order `p01` → `p02` → `p03` so `p02` builds on `p01`'s chat delivery/placement patterns and shared schema/wiring edits stay serialized.
- **FXC-I2 / r1**: No backward compatibility. Edit `migrations/20260817000000_init_schema.sql` in place and regenerate `.sqlx/` metadata (`cargo sqlx prepare -- --all-targets`) against a freshly migrated database whenever SQL changes.
- **FXC-I3 / r1**: Commits only after the user explicitly confirms; no pushes. Preserve pre-existing untracked `.trail/learnings/2026-12-12-gate-and-review-rework-in-the-mac02.md`.
- **FXC-I4 / r1**: Test databases are phase-owned (`openbot_fxc_<phase>_author`, `openbot_fxc_<phase>_review`) on the local PostgreSQL server; never run tests against the dev database or another phase's database.
- **FXC-I5 / r1**: Workflow is `implement-neon-reviewed-2-4`. Antigravity host-default auto-compaction is in effect (no 75% override). Check `agy usage --json` at each phase start: if `3p-weekly` is `0%`, use fallback Reviewer B (`gemini-4-neon-high` via `invoke_subagent`, `TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`). Kill Reviewer B at every phase boundary.

## Phase directory

| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| p01 | ACCEPTED (`FXC-P01-B1-R2` + `FXC-P01-B2-R2` PASS, digest `1285b2cc966c095e147d7ee8e030a20d94cd1993903d29741ea4e0513a4e2328`; Reviewer B killed) | /Users/mac02/dev/openbot | `/Users/mac02/dev/openbot/plan/fix-connections/phases/p01/docs/TASK.md`, `HANDOFF.md`, `REVIEW.md` |
| p02 | ACCEPTED (`FXC-P02-B1-R2` + `FXC-P02-B2-R1` PASS, digest `574e03f13fa5afc7d2b35177c928e81e5ad35537e7b14b0a2917a411d3bbe9d5`; Reviewer B killed) | /Users/mac02/dev/openbot | `/Users/mac02/dev/openbot/plan/fix-connections/phases/p02/docs/TASK.md`, `HANDOFF.md`, `REVIEW.md` |
| p03 | ACCEPTED (`FXC-P03-G1` R2 + `FXC-P03-B1-R1` PASS, digest `cd9e4b88b0c36d43a41f4476ddee46f22c0e395da779cf4e012a9d0a6302a80c`; Reviewer B killed) | /Users/mac02/dev/openbot | `/Users/mac02/dev/openbot/plan/fix-connections/phases/p03/docs/TASK.md`, `HANDOFF.md`, `REVIEW.md` |

## Cross-phase notices

- **FXC-X1 / r1 (from p01 → p02, p03):** `migrations/20260817000000_init_schema.sql` now includes `message_deliveries_company_id_dest_transport_key`, `message_delivery_interactive_prompts`, `'modal_opened'` in `valid_inbound_event_ignore_reason`, and `'reply_chat'` in channel-reply SQL guards. `DeliveryWorker` accepts `with_wakeups(Arc<Notify>)`, `ExternalCorrelationStore` exposes `outbound_thread_placement`, and `derive_outbound_thread_key` lives in `src/application/transport/delivery.rs`. `p02` can reuse `delivery_wakeups`, `outbound_thread_placement`, `derive_outbound_thread_key`, and `MessagePlanner::new(composer, correlation, app_domain)`.
- **FXC-X2 / r1 (from p02 → p03):** `migrations/20260817000000_init_schema.sql` now includes `messages.interactive_prompt` and `workflow_integration_card_waits`. `application::workflow::registry::TYPES` currently has 27 step kinds (including `integration.request_connect` and `integration.request_secret`); adding `watch.skip_item` in `p03` will grow `TYPES` to 28.
- **FXC-X3 / r1 (p03 closed):** `migrations/20260817000000_init_schema.sql` now includes `watch_seen_items.skipped_by_run_id` and `watch_seen_items.recheck_pending`. `application::workflow::registry::TYPES` now has 28 step kinds (adding `watch.skip_item`), `ProductionHandler` wires `WatchSkipRuntime`, `ChangeWatchQueue::mark_item_skipped` is removed in favor of the shared transactional `change_watchers::mark_item_skipped_on`, and `touch_seen_items_on` is decoupled from `upsert_seen_items_on`. All three phases (`p01`, `p02`, `p03`) are accepted.
