# Plan coordination: agent-builder-debugging

- Authority: /Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/agent-builder-debugging/COORDINATION.md
- Writer: Root/Author session `75de420e-595a-45e4-97db-0babcafec1bf` (Gemini 4 Neon (High)) in `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot`
- Revision: 1

## Plan-wide instructions
- **ABD-PW001 / r1**: Follow `plan/agent-builder-debugging/README.md` phase order (`p01` → `p02` → `p03` → `p04`) sequentially in `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` (starting commit `72906233e222efa00880cb93fe84410e3c025032`, branch `main`), accepting each phase before starting dependent phases (`p03` depends on `p02`'s `ToolCallTrail` read).
- **ABD-PW002 / r1**: No backward compatibility; do not add backfills, compatibility shims, or legacy decoders. Do not raise `model_calls` or step deadlines or add a full JSON Schema to `document` (see `README.md#not-in-scope`).
- **ABD-PW003 / r1**: Follow repository `AGENTS.md`, `src/AGENTS.md`, `src/application/AGENTS.md`, `src/adapters/persistence/AGENTS.md`, `src/adapters/http/AGENTS.md`, and `src/adapters/http/pages/AGENTS.md`. Do not commit without explicit user authorization.

## Phase directory
| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| p01 | `75de420e-595a-45e4-97db-0babcafec1bf` | `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` | `plan/agent-builder-debugging/phases/p01/docs/TASK.md`, `plan/agent-builder-debugging/phases/p01/docs/HANDOFF.md` |
| p02 | `75de420e-595a-45e4-97db-0babcafec1bf` | `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` | `plan/agent-builder-debugging/phases/p02/docs/TASK.md`, `plan/agent-builder-debugging/phases/p02/docs/HANDOFF.md` |
| p03 | `75de420e-595a-45e4-97db-0babcafec1bf` | `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` | `plan/agent-builder-debugging/phases/p03/docs/TASK.md`, `plan/agent-builder-debugging/phases/p03/docs/HANDOFF.md` |
| p04 | `75de420e-595a-45e4-97db-0babcafec1bf` | `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot` | `plan/agent-builder-debugging/phases/p04/docs/TASK.md`, `plan/agent-builder-debugging/phases/p04/docs/HANDOFF.md` |

## Cross-phase notices
None.
