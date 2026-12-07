# Plan coordination: blueprint-integration-portability

- Authority: /Users/mac02/dev/openbot/plan/blueprint-integration-portability/COORDINATION.md
- Writer: root conversation `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` in `/Users/mac02/dev/openbot` (branch `main`)
- Revision: 4

## Plan-wide instructions
- **No backward compatibility:** Edit `migrations/20260817000000_init_schema.sql` in place and reset local/test databases (`./scripts/reset-db.sh --all`). Do not add backfills, dual reads/writes, legacy decoders, or compatibility shims.
- **Sequential single-worktree phases:** `p01` -> `p02` -> `p03` execute sequentially in `/Users/mac02/dev/openbot` (branch `main`), with independent review and explicit phase acceptance before starting each dependent phase.
- **Preserved pre-existing untracked files:** Leave the four pre-existing untracked `.trail/learnings/2026-11-24-*` and `2026-11-25-*` files untouched.

## Phase directory
| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| `p01` | `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (`accepted in phase`, digest `85dfccfae52f6e89a84ede1ba41981302b2b064c37b22e194a9d903b88b8f406`) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/phases/p01/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/phases/p01/docs/HANDOFF.md` |
| `p02` | `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (`accepted in phase`, digest `fe8f570530c427bd89fbaed532213da5c967b6cf488e047be33e5731a4c572ba`) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/phases/p02/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/phases/p02/docs/HANDOFF.md` |
| `p03` | `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (`accepted in phase`, digest `c6ce0520fb2b962021acc09b9ea6a0f8ed4d68cc2a61832108a1b69421fe82c2`) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/phases/p03/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/phases/p03/docs/HANDOFF.md` |

## Cross-phase notices
None.
