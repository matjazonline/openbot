# Plan coordination: builder-workflow

- Authority: /Users/mac02/dev/openbot/plan/builder-workflow/COORDINATION.md
- Writer: root conversation `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` in `/Users/mac02/dev/openbot` (branch `main`)
- Revision: 4

## Plan-wide instructions
- **No backward compatibility:** Edit `migrations/20260817000000_init_schema.sql` in place and reset local/test databases (`./scripts/reset-db.sh --all`). Do not add backfills, dual reads/writes, legacy decoders, or compatibility shims.
- **Sequential single-worktree phases:** `p01` -> `p02` -> `p03` execute sequentially in `/Users/mac02/dev/openbot` (branch `main`), with independent review and explicit phase acceptance before starting each dependent phase.
- **Starting base commit:** `0bbaa083386b44b86f130d4683e46b4d4d2232a5` (on top of `blueprint-integration-portability`).
- **Preserved pre-existing untracked files:** Leave the four pre-existing untracked `.trail/learnings/2026-11-24-*` and `2026-11-25-*` files untouched.

## Phase directory
| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| `p01` | `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (`accepted in phase`, digest `6b6d461fc1b0bd7c180376937aed88264f23469a1707db7eaa1027c33e74d699`) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/builder-workflow/phases/p01/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/builder-workflow/phases/p01/docs/HANDOFF.md` |
| `p02` | `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (`accepted in phase`, digest `3f756790f2e047862ea2defb1f1b7fe1cbde89e9bbb6c82f99870fa8cbeabf3c`) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/builder-workflow/phases/p02/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/builder-workflow/phases/p02/docs/HANDOFF.md` |
| `p03` | `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4` (`accepted in phase`, digest `76adfa345d918986b34c5bcb2368e28d68d804b781e204bd74be195132e5c926`) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/builder-workflow/phases/p03/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/builder-workflow/phases/p03/docs/HANDOFF.md` |

## Cross-phase notices
All three phases (`p01`, `p02`, `p03`) are complete and accepted in phase.
