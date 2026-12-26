# Plan coordination: google-sheets

- Authority: `/Users/mac02/orca/workspaces/openbot/gmail/plan/google-sheets/COORDINATION.md`
- Writer: root session `180696da-1dbd-4ab0-afc2-e7469e1b9f5a` (Gemini Neon (High)) in `/Users/mac02/orca/workspaces/openbot/gmail`
- Revision: 6

## Plan-wide instructions
- **GS-PW-01 / r1**: No backward compatibility (`plan/google-sheets/README.md`, `AGENTS.md`). Edit `migrations/20260817000000_init_schema.sql` in place and regenerate `.sqlx/` offline metadata whenever SQL changes.
- **GS-PW-02 / r1**: Keep Sheets authorization independent of Gmail and Calendar grants; reuse `INTEGRATION_GOOGLE_MCP_CLIENT_ID` and `INTEGRATION_GOOGLE_MCP_CLIENT_SECRET`; never expose vault tokens or OAuth client secrets to the browser.
- **GS-PW-03 / r1**: Enforce `scripts/integration-boundary.py`, `scripts/transport-boundary-check.sh`, `scripts/check-integration-docs.py`, `scripts/workflow-sample-boundary.py`, and `cargo test --locked --offline --test source_modules` on touched paths, plus final `./scripts/check.sh` and `trail check`.

## Phase directory
| Phase | Owner/session | Worktree | Status | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- | --- |
| `p01` | `180696da-1dbd-4ab0-afc2-e7469e1b9f5a` | `/Users/mac02/orca/workspaces/openbot/gmail` | `accepted in phase` (`GS-P01-B1-R2`, digest `bf018c5890408ea9f375a505116173e282ad9a4264d90337c0c2601b754c10d2`) | `plan/google-sheets/phases/p01/docs/TASK.md`, `plan/google-sheets/phases/p01/docs/HANDOFF.md` |
| `p02` | `180696da-1dbd-4ab0-afc2-e7469e1b9f5a` | `/Users/mac02/orca/workspaces/openbot/gmail` | `accepted in phase` (`GS-P02-B1-R2`, digest `b7579d4a50278c19a8225007201b6dbdd19921b2c2e1f1d108d6723bfae03540`) | `plan/google-sheets/phases/p02/docs/TASK.md`, `plan/google-sheets/phases/p02/docs/HANDOFF.md` |
| `p03` | `180696da-1dbd-4ab0-afc2-e7469e1b9f5a` | `/Users/mac02/orca/workspaces/openbot/gmail` | `accepted in phase` (`GS-P03-B1-R2`, digest `30467fb3fc9e8366b95eee35409c2b8279403652b181afb504e479d8b502cd1b`) | `plan/google-sheets/phases/p03/docs/TASK.md`, `plan/google-sheets/phases/p03/docs/HANDOFF.md` |
| `p04` | `180696da-1dbd-4ab0-afc2-e7469e1b9f5a` | `/Users/mac02/orca/workspaces/openbot/gmail` | `accepted in phase` (`GS-P04-B1-R1`, digest `80eeb87a58f26612805c03bc09cf9822f62c063887ca320b66d86f7b7e6425d2`) | `plan/google-sheets/phases/p04/docs/TASK.md`, `plan/google-sheets/phases/p04/docs/HANDOFF.md` |
| `p05` | `180696da-1dbd-4ab0-afc2-e7469e1b9f5a` | `/Users/mac02/orca/workspaces/openbot/gmail` | `accepted in phase` (`GS-P05-B1-R2`, digest `50d0a3fdf0a9ee9f18f4636de1109025997e50cbfe3db9dcbdac112061190b53`) | `plan/google-sheets/phases/p05/docs/TASK.md`, `plan/google-sheets/phases/p05/docs/HANDOFF.md` |

## Cross-phase notices
### google-sheets-C001 / r1
- State: satisfied
- Origin: `p01` (`GS-P01-D1/r2`, `GS-P01-B1-R2`)
- Targets: `p02`
- Responses: `p02 -> satisfied` (`GS-P02-B1-R2` PASS, note `GS-P02-B1-R2-N1`, digest `b7579d4a50278c19a8225007201b6dbdd19921b2c2e1f1d108d6723bfae03540`).
