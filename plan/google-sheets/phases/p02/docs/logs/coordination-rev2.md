# Plan coordination: google-sheets

- Authority: `/Users/mac02/orca/workspaces/openbot/gmail/plan/google-sheets/COORDINATION.md`
- Writer: root session `180696da-1dbd-4ab0-afc2-e7469e1b9f5a` (Gemini Neon (High)) in `/Users/mac02/orca/workspaces/openbot/gmail`
- Revision: 2

## Plan-wide instructions
- **GS-PW-01 / r1**: No backward compatibility (`plan/google-sheets/README.md`, `AGENTS.md`). Edit `migrations/20260817000000_init_schema.sql` in place and regenerate `.sqlx/` offline metadata whenever SQL changes.
- **GS-PW-02 / r1**: Keep Sheets authorization independent of Gmail and Calendar grants; reuse `INTEGRATION_GOOGLE_MCP_CLIENT_ID` and `INTEGRATION_GOOGLE_MCP_CLIENT_SECRET`; never expose vault tokens or OAuth client secrets to the browser.
- **GS-PW-03 / r1**: Enforce `scripts/integration-boundary.py`, `scripts/transport-boundary-check.sh`, `scripts/check-integration-docs.py`, `scripts/workflow-sample-boundary.py`, and `cargo test --locked --offline --test source_modules` on touched paths, plus final `./scripts/check.sh` and `trail check`.

## Phase directory
| Phase | Owner/session | Worktree | Status | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- | --- |
| `p01` | `180696da-1dbd-4ab0-afc2-e7469e1b9f5a` | `/Users/mac02/orca/workspaces/openbot/gmail` | `accepted in phase` (`GS-P01-B1-R2`, digest `bf018c5890408ea9f375a505116173e282ad9a4264d90337c0c2601b754c10d2`) | `plan/google-sheets/phases/p01/docs/TASK.md`, `plan/google-sheets/phases/p01/docs/HANDOFF.md` |
| `p02` | `180696da-1dbd-4ab0-afc2-e7469e1b9f5a` | `/Users/mac02/orca/workspaces/openbot/gmail` | `in progress` | `plan/google-sheets/phases/p02/docs/TASK.md`, `plan/google-sheets/phases/p02/docs/HANDOFF.md` |

## Cross-phase notices
### google-sheets-C001 / r1
- State: active
- Origin: `p01` (`GS-P01-D1/r2`, `GS-P01-B1-R2`)
- Targets: `p02`
- Instruction/change: Phase 1 intentionally left fail-closed guards on `sheets_mcp` in `FirstPartyManifestSource::list_entries`, `install_google_mcp`, `integration_bindings/google.rs`, `AuthenticatedExecution::validate`/`discover_mcp`, and `company_mcp_google_setup_check`. Phase 2 unlocks these alongside per-file/tool department grants (`(spreadsheet_id, tool)` policy), revisioned consent digest inclusion, and centralized explicit-workflow-selection enforcement at the trusted integration boundary.
- Dependencies/order: Built on accepted `p01` artifact `bf018c5890408ea9f375a505116173e282ad9a4264d90337c0c2601b754c10d2`.
- Evidence/review: `GS-P01-AG-R2` PASS, `GS-P01-B1-R2` PASS (`plan/google-sheets/phases/p01/docs/REVIEW.md`).
- Verification: `sheets_grant_`, `unit_resource_`, `vault_binding_`, `scripts/integration-boundary.py`.
- Responses: `p02 -> pending`
