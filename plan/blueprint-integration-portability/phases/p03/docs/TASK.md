# Phase `p03` Task Record — Integration and final verification gate

## Metadata
- **Plan:** `blueprint-integration-portability` (`/Users/mac02/dev/openbot/plan/blueprint-integration-portability/README.md`)
- **Phase ID:** `p03`
- **Source requirements:** `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/03-integration-and-verification.md`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/phases/p03/docs`
- **Root / Author (A):** conversation `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4`, Gemini 4 Neon (High)
- **Reviewer (B):** `fd9d06a2-1c3c-4125-9efa-89b8ce88d8d0` (`TypeName: "reviewer"`, Gemini 4 Neon High fallback — `agy usage --json` verified `Claude and GPT models` `3p-weekly` at `0%` remaining, resets `2026-12-12T12:10:26Z`; terminated cleanly at phase boundary)
- **Context handling:** Antigravity host-default auto-compaction (~512k); no 75% auto-compaction override available.
- **Worktree / branch:** `/Users/mac02/dev/openbot`, branch `main`
- **Starting commit / review base:** `3a1ea719f1318a87e442844466ec99d64fb4d105` (with accepted `p01` digest `85dfccfae52f6e89a84ede1ba41981302b2b064c37b22e194a9d903b88b8f406` and accepted `p02` digest `fe8f570530c427bd89fbaed532213da5c967b6cf488e047be33e5731a4c572ba`)
- **Current HEAD / digest:** `c6ce0520fb2b962021acc09b9ea6a0f8ed4d68cc2a61832108a1b69421fe82c2` (`BIP-P03-B1-R1`)
- **Snapshot exclusions:** `plan/blueprint-integration-portability/COORDINATION.md`, `plan/blueprint-integration-portability/phases/p01/docs`, `plan/blueprint-integration-portability/phases/p02/docs`, `plan/blueprint-integration-portability/phases/p03/docs`
- **Preserved pre-existing changes:**
  - `.trail/learnings/2026-11-24-customer-and-prospect-records-need-a-mac02.md`
  - `.trail/learnings/2026-11-24-prospect-records-and-campaign-tracking-belong-mac02.md`
  - `.trail/learnings/2026-11-25-customer-records-and-the-visitor-cookie-mac02-2.md`
  - `.trail/learnings/2026-11-25-customer-records-and-the-visitor-cookie-mac02.md`
- **Prerequisites:** Phase `p01` (`accepted in phase`), Phase `p02` (`accepted in phase`).
- **Plan coordination:** `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/COORDINATION.md` (rev `4`; last checked rev `3`, pinned at `logs/coordination-rev3.md`).
- **Status:** `accepted in phase` (`BIP-P03-B1-R1` explicit **PASS** via `BIP-P03-B1-R1-N1`; digest `c6ce0520fb2b962021acc09b9ea6a0f8ed4d68cc2a61832108a1b69421fe82c2` recomputed and verified unchanged).

## Acceptance Mapping (Verification Plan for `BIP-P03-B1`)
| Criterion / source | Production path and case | Decisive assertion | Actual check / evidence | Status |
| --- | --- | --- | --- | --- |
| 03A-1: Integrated end-to-end portability | `src/adapters/persistence/blueprint_portability_tests.rs::blueprint_integration_portability_e2e_across_units_and_companies` (Company A + Company B + local HTTP & MCP servers) | Editor publish (HTTP+MCP) + agent HTTP grant -> `billing` export (no `http_tool`/`binding_resources`) -> multi-desk reuse (`billing-eu`/`billing-us`, 0 cross hits, 1 YAML copy) -> round-trip 0 ops before & after slug rename -> cross-company apply & execution in Company B (0 hits on A) -> soft-deleted MCP + slug reuse emits `Omission::ProcedureOperation` without naming new connection | `logs/p03-focused-families.txt`, `logs/p03-e2e.txt` (2/2 E2E, 19/19 across all 9 focused families) | PASS |
| 03A-2: Competing slug rename vs apply race | `src/adapters/persistence/blueprint_portability_tests.rs::blueprint_integration_portability_e2e_competing_slug_rename_races_apply` | Concurrent `rename_http_slug` vs `apply_blueprint` behind `tokio::sync::Barrier` completes without deadlock and enforces atomic outcome (`(1, 1)` or `(0, 0)` with zero partial writes) | `logs/p03-focused-families.txt`, `logs/p03-e2e.txt` | PASS |
| 03A-3: Docs & trail accuracy | `docs/blueprints.md`, `docs/gmail-workflows.md`, `src/main.rs` (`NO_BACKWARD_COMPATIBILITY_NOTES`), `trail build`/`trail check` | Docs name only real config keys (`slug` in HTTP create/rename API, blueprint `http`/`operations`/`resources`/omissions), `blueprint_docs_fields_` (2/2) and `check-integration-docs.py` (PASS), `trail build` refreshed; `trail check` emitted 1 keyword-overlap false positive at `migrations/20260817000000_init_schema.sql:6155` (`CHECK` + `workflow_version_*_selections` + `tool_name` matching unrelated Nov 17 `PublishedBundle` agent-tool learning) | `logs/p03-focused-families.txt`, `logs/p03-boundary-and-js.txt`, `logs/p03-scripts-and-css.txt` | PASS |
| 03B-1: Final full-suite verification gate | Fresh disposable PostgreSQL `open_bots_bip_p03_gate` (dropped after gate) + `.github/workflows/ci.yml` checks | Fresh migrations + `sqlx prepare --check`, `cargo fmt --check`, `git diff --check`, `cargo check --locked --offline --all-targets`, `cargo clippy --locked --offline --all-targets -- -D warnings`, isolated full DB suite (5,748 passed + 1 load-timeout rerun PASS + 6 bin PASS + 8 integration PASS = 5,763 passed; 8 `cloudroom_*` need unbuilt Node plugin), `blueprint-hold-budget.sh` (5/5), `lease-budget.sh` (23 ops), `stack-budget.sh` filtered to blueprint/http/mcp/agent_runtime/rig (447/447 at 2048 KiB), Python boundary scripts, pure Node tests (12/12). Explicitly NOT EXERCISED: `npm run check:css`, Playwright browser protocol tests, `scripts/transport-boundary-check.sh` (`rg`), `integrations/cloudroom-plugin` Node build | `logs/BIP-P03-B1-R1.evidence.json` + retained logs | PASS (with documented local tool unavailability) |

## Check Results
- Evidence manifest: `logs/BIP-P03-B1-R1.evidence.json` (validated via `check-evidence.py`).
- Focused families (`-- --list` verified nonzero before run, 19/19 PASS under `scripts/test-network-isolation.sh`):
  - `http_slug_`: 4
  - `blueprint_http_grant_`: 2
  - `blueprint_available_http_`: 1
  - `blueprint_doc_operations_`: 1
  - `blueprint_doc_resources_`: 1
  - `blueprint_docs_fields_`: 2
  - `blueprint_carried_operations_`: 3
  - `blueprint_binding_resources_`: 3
  - `blueprint_integration_portability_e2e_`: 2
- Full-suite & budget checks against fresh disposable DB `open_bots_bip_p03_gate` (dropped on completion):
  - `SQLX_OFFLINE=false cargo sqlx migrate run`: PASS (`logs/p03-fresh-migrate-and-sqlx.txt`)
  - `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`: PASS (`logs/p03-fresh-migrate-and-sqlx.txt`)
  - `cargo fmt --all -- --check` & `git diff --check`: PASS (`logs/p03-boundary-and-js.txt`)
  - `cargo check --locked --offline --all-targets`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `cargo test --locked --offline --all-targets --no-run`: PASS (`logs/p03-check-clippy.txt`)
  - `scripts/test-network-isolation.sh cargo test --locked --offline --all-targets`: 5,748 passed, 9 failed, 39 ignored (`logs/p03-full-suite.txt`). 8 failures are `cloudroom_*` tests needing unbuilt `integrations/cloudroom-plugin/node_modules`; 1 failure (`room_transport_an_emailed_question_is_answered_by_email_and_resumes_the_turn`) hit statement timeout under full parallel suite load and passed on isolated rerun (`logs/p03-rerun-and-bins.txt`), along with `--bin open_bots` (6/6) and `--test source_modules` (8/8).
  - `scripts/test-network-isolation.sh scripts/blueprint-hold-budget.sh --offline`: PASS (5/5, all 12 timing kinds within budget) (`logs/p03-blueprint-hold-budget.txt`)
  - `scripts/test-network-isolation.sh scripts/lease-budget.sh --offline`: PASS (23 measured ops, all under 50% attempt bound) (`logs/p03-lease-budget.txt`)
  - `scripts/test-network-isolation.sh scripts/stack-budget.sh --offline -- blueprint_ http_slug_ workflow_http_ workflow_mcp_ agent_runtime_tests rig::`: PASS (447 passed, 0 failed, 5 ignored at 2048 KiB thread stack) (`logs/p03-stack-budget.txt`)
  - Python boundary & doc scripts (`workflow-sample-boundary.py` + tests, `integration-boundary.py` + tests, `check-integration-docs.py`, `workflow-evidence.py` tests): PASS (`logs/p03-boundary-and-js.txt`)
  - Pure Node tests (`sse-navigation.mjs`, `agent-runtime.mjs`, `building-pathfinding.test.mjs`): PASS (12/12) (`logs/p03-node-pure.txt`)
- Explicitly unavailable locally (`NOT EXERCISED` — must be run in CI):
  - `npm run check:css` (`node_modules/.bin/tailwindcss` absent; verified all 11 CSS classes added in `src/adapters/http/pages/` are already present in `assets/app.css`)
  - Playwright browser protocol tests (`node_modules/@playwright/test` and Chromium absent)
  - `scripts/transport-boundary-check.sh` (`rg` not installed on host PATH)
  - `integrations/cloudroom-plugin` Node build (8 `cloudroom_*` tests & unfiltered `stack-budget.sh --offline`)
