# Plan coordination: blueprint-integration-portability

- Authority: /Users/mac02/dev/openbot/plan/blueprint-integration-portability/COORDINATION.md
- Writer: root conversation `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` in `/Users/mac02/dev/openbot` (branch `main`)
- Revision: 1

## Plan-wide instructions
- **No backward compatibility:** Edit `migrations/20260817000000_init_schema.sql` in place and reset local/test databases (`./scripts/reset-db.sh --all`). Do not add backfills, dual reads/writes, legacy decoders, or compatibility shims.
- **Sequential single-worktree phases:** `p01` -> `p02` -> `p03` execute sequentially in `/Users/mac02/dev/openbot` (branch `main`), with independent review and explicit phase acceptance before starting each dependent phase.
- **Preserved pre-existing untracked files:** Leave the four pre-existing untracked `.trail/learnings/2026-11-24-*` and `2026-11-25-*` files untouched.

## Phase directory
| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| `p01` | `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/phases/p01/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/phases/p01/docs/HANDOFF.md` |

## Cross-phase notices
None.
