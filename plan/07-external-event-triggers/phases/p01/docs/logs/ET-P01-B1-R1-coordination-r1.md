# Plan coordination: 07-external-event-triggers

- Authority: /Users/mac02/dev/openbot/plan/07-external-event-triggers/COORDINATION.md
- Writer: Root/Author (conversation `1561246a-e8e0-4d2a-8a76-c4ac00bd70e3`, `/Users/mac02/dev/openbot`)
- Revision: 1

## Plan-wide instructions
- **ET-PWI-001 / r1 (No backward compatibility):** Per `/Users/mac02/dev/openbot/AGENTS.md` and `plan/07-external-event-triggers/README.md`, do not add data backfills, dual reads/writes, legacy decoders, compatibility shims, or staged rollouts for existing data. Schema updates edit `migrations/20260817000000_init_schema.sql` directly and verify against a fresh disposable PostgreSQL database (`SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`). All six plan files are already registered in `NO_BACKWARD_COMPATIBILITY_NOTES` in `src/main.rs`.
- **ET-PWI-002 / r1 (Preserve layer & boundary invariants):** Obey `scripts/transport-boundary-check.sh` and `scripts/integration-boundary.py` strictly: `src/domain/` and `src/application/` must never import `adapters::`, `sqlx`, `axum`, `lettre`, etc.; integration custody tables remain exclusive to `src/adapters/persistence/integrations/`.
- **ET-PWI-003 / r1 (Fail-closed security & secret custody):** Webhook signing secrets use `enc:v2` AES-256-GCM envelope encryption (`src/adapters/persistence/credentials/envelope.rs`) bound to `(company_id, trigger_id, slot)` AAD. Secrets are never exported in Blueprints, never re-rendered in HTML responses after initial creation/rotation, and never logged. Unsigned/invalid webhook requests fail closed before `InboundEventInbox` insert or leaking binding state.
- **ET-PWI-004 / r1 (Bounded work & zero-LLM unchanged polls):** Every external payload, filter rule, projection, seen-item cursor table, dedup key table, rate limit, and poll batch is explicitly bounded. Change-watchers run HTTP/MCP fetches and deterministic diffing at $0 LLM cost and admit runs only on detected change (or explicit `emit_on_no_change`).
- **ET-PWI-005 / r1 (Blueprint docs parity & UI/CSS hygiene):** Every new Blueprint document type/field must update `docs/blueprints.md` and `src/application/blueprint/docs_fields_tests.rs`. Phase 04 UI work must obey `src/adapters/http/pages/AGENTS.md` (no inline `<script>`, no daisyUI v4 `*-bordered` classes, "desk" instead of "channel" in UI copy, Tailwind/daisyUI classes compiled into `assets/app.css`).
- **ET-PWI-006 / r1 (Plan 01 & Plan 04 integration stance):** Neither `plan/01-eval-sandbox-companies` (sandbox company flag) nor `plan/04-enterprise-identity-and-audit` (enterprise SCIM/audit tables) is implemented yet on this branch. Live `run_as` member authority is enforced via OpenBots' existing membership/association authorization (`WorkflowAuthorization` + `management::authorize_association_on`), and sandbox-company / audit hooks are designed as clean, pluggable application traits/policies (defaulting to live execution / structured tracing + existing audit hooks, with explicit test doubles verifying sandbox blocking) without inventing unmerged schema columns from Plans 01/04.

## Phase directory
| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths | Status |
| --- | --- | --- | --- | --- |
| `p01` | `1561246a-e8e0-4d2a-8a76-c4ac00bd70e3` (Gemini 4 Neon High) | `/Users/mac02/dev/openbot` | `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p01/docs/TASK.md`, `/Users/mac02/dev/openbot/plan/07-external-event-triggers/phases/p01/docs/HANDOFF.md` | `in progress (architecture gate ET-P01-G1)` |

## Cross-phase notices
None.
