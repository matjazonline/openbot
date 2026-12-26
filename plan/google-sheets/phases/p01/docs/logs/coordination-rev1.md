# Plan coordination: google-sheets

- Authority: `/Users/mac02/orca/workspaces/openbot/gmail/plan/google-sheets/COORDINATION.md`
- Writer: root session `180696da-1dbd-4ab0-afc2-e7469e1b9f5a` (Gemini Neon (High)) in `/Users/mac02/orca/workspaces/openbot/gmail`
- Revision: 1

## Plan-wide instructions
- **GS-PW-01 / r1**: No backward compatibility (`plan/google-sheets/README.md`, `AGENTS.md`). Edit `migrations/20260817000000_init_schema.sql` in place and regenerate `.sqlx/` offline metadata whenever SQL changes.
- **GS-PW-02 / r1**: Keep Sheets authorization independent of Gmail and Calendar grants; reuse `INTEGRATION_GOOGLE_MCP_CLIENT_ID` and `INTEGRATION_GOOGLE_MCP_CLIENT_SECRET`; never expose vault tokens or OAuth client secrets to the browser.
- **GS-PW-03 / r1**: Enforce `scripts/integration-boundary.py`, `scripts/transport-boundary-check.sh`, `scripts/check-integration-docs.py`, `scripts/workflow-sample-boundary.py`, and `cargo test --locked --offline --test source_modules` on touched paths, plus final `./scripts/check.sh` and `trail check`.

## Phase directory
| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| `p01` | `180696da-1dbd-4ab0-afc2-e7469e1b9f5a` | `/Users/mac02/orca/workspaces/openbot/gmail` | `plan/google-sheets/phases/p01/docs/TASK.md`, `plan/google-sheets/phases/p01/docs/HANDOFF.md` |

## Cross-phase notices
None.
