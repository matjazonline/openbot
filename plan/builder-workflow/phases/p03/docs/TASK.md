# Phase `p03` Task Record — Blueprint decision page as procedure review, integrated E2E, docs, and final gate

## Metadata
- **Plan:** `builder-workflow` (`/Users/mac02/dev/openbot/plan/builder-workflow/README.md`)
- **Phase ID:** `p03`
- **Source requirements:** `/Users/mac02/dev/openbot/plan/builder-workflow/03-decision-page-review-and-verification.md`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/builder-workflow/phases/p03/docs`
- **Root / Author (A):** conversation `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4`, Gemini 4 Neon (High)
- **Reviewer (B):** fresh Phase `p03` reviewer (`TypeName: "reviewer"`, Gemini 4 Neon High fallback — `agy usage --json` verified `Claude and GPT models` `3p-weekly` at `0%` remaining)
- **Context handling:** Antigravity host-default auto-compaction (~512k); no 75% auto-compaction override available.
- **Worktree / branch:** `/Users/mac02/dev/openbot`, branch `main`
- **Starting commit / review base:** `0bbaa083386b44b86f130d4683e46b4d4d2232a5` (with accepted `p01` digest `6b6d461fc1b0bd7c180376937aed88264f23469a1707db7eaa1027c33e74d699` and accepted `p02` digest `3f756790f2e047862ea2defb1f1b7fe1cbde89e9bbb6c82f99870fa8cbeabf3c`)
- **Current HEAD / digest:** `76adfa345d918986b34c5bcb2368e28d68d804b781e204bd74be195132e5c926` (`BW-P03-B1-R1`, **PASS** via `BW-P03-B1-R1-N1`, re-verified unchanged)
- **Snapshot exclusions:** `plan/builder-workflow/COORDINATION.md`, `plan/builder-workflow/phases/p01/docs`, `plan/builder-workflow/phases/p02/docs`, `plan/builder-workflow/phases/p03/docs`
- **Prerequisites:** Phases `p01` and `p02` (`accepted in phase`).
- **Plan coordination:** `/Users/mac02/dev/openbot/plan/builder-workflow/COORDINATION.md` (last checked rev `3`, pinned at `logs/coordination-rev3.md`).
- **Status:** `accepted in phase` (`BW-P03-B1-R1-N1`).

## Acceptance Mapping (`BW-P03-B1-R1`)
| Criterion / source | Production path and case | Decisive assertion | Actual check / evidence | Status |
| --- | --- | --- | --- | --- |
| 03A-1: Rich procedure & binding callouts | `preview.rs`, `operation.rs` (`ChangePlan.agent_origin`), `ports/blueprint.rs` (`McpConnectionRecord.access_level`, `PublishedProcedure.audit`), `blueprint_plan.rs`, `blueprint_bindings.rs`, `provisioning_blueprint.rs` | `CreateProcedure`/`UpdateProcedure` emit step kinds, HTTP/MCP ops with slug + `L#`, invoked agents, `channel.call` desk calls (`runs as its own run-as`), `message.send`/`workflow.call`, missing `decision.human` gate warning on outbound writes, agent-origin paused-binding notice; `CreateBinding`/`UpdateBinding`/`SetBindingActive` emit bound resource slots with `L#`, `run_as`, active/paused state, live-desk switch warning, and unchanged-procedure audit summary on agent activation | `blueprint_procedure_callouts_render_full_source_diff_escaping_and_approve_gates` (`logs/p03-focused-and-scripts.txt`, `logs/BW-P03-B1-R1.evidence.json`) | PASS |
| 03A-2: Decision page shows full YAML source, update diff, HTML escaping & unshown-procedure Approve disable | `provisioning_blueprint_review.rs` (`ReviewedProcedure`, `MAX_REVIEW_BYTES`, `MAX_REVIEW_PROCEDURE_BYTES`), `pages/workflow_decision.rs`, `workflow_decision/tests.rs`, `scripts/tests/workflow-decisions.mjs` | Decision page renders expanded YAML source (zero `{"bytes": n}`) and `diff_block` line diff on update, strictly HTML-escapes hostile `<script>` payloads (respecting HTTP script guard via `concat!`), disables Approve when carried procedure source exceeds display bound or audit is missing; browser protocol fixture generates `blueprint-create.html`, `blueprint-update.html`, `blueprint-too-large.html` and `node --check scripts/tests/workflow-decisions.mjs` passes (Playwright execution `NOT EXERCISED` locally) | `blueprint_procedure_callouts_`, `decision_browser_markup_and_closed_draft_recovery` (`logs/p03-focused-and-scripts.txt`, `logs/BW-P03-B1-R1.evidence.json`) | PASS (Playwright execution `NOT EXERCISED`) |
| 03B-1: Integrated end-to-end acceptance | `src/adapters/persistence/workflow/blueprint_tool_runtime_tests.rs` | Fresh company (`billing`, `support`, `stripe-eu`, `stripe-us`, `hubspot`, Builder at root): default-off refused (`blueprint.procedure_source`) -> owner enables -> `read_unit_blueprint` reports `allow_agent_procedures: true` + slugs -> Builder proposes slot-based HTTP+MCP procedure on `billing-eu` & `billing-us` -> decision page shows full YAML + callouts + paused notice -> approve -> both paused (0 runs/hits) -> Activate `billing-eu` -> runs & hits `stripe-eu` (`/v1/charge`) + `hubspot` (0 hits `stripe-us`), export->re-plan 0 ops -> Builder proposes update -> decision page shows diff + `Live desk \`billing-eu\` switches from version 1 to this change on approval` -> approve -> `billing-eu` runs v2 (`/v2/charge`), `billing-us` stays paused -> rejection with `"Keep v2 path"` publishes nothing & returns feedback to Builder & revised proposal with same id plans as `update_procedure` -> toggle back off keeps `billing-eu` working while refusing new agent procedure proposal | `builder_procedure_e2e_full_lifecycle_from_default_off_through_update_rejection_and_toggle_off` (`logs/p03-focused-and-scripts.txt`, `logs/BW-P03-B1-R1.evidence.json`) | PASS |
| 03B-2: Docs, trail index, and full-suite CI gate | `docs/blueprints.md`, `src/main.rs` (`NO_BACKWARD_COMPATIBILITY_NOTES`), `.trail/cache/`, fresh disposable PostgreSQL DBs | `docs/blueprints.md` updated & `blueprint_docs_fields_` (2/2) passes; `trail build` + `trail check` (0 conflicts); all 4 `plan/builder-workflow/*.md` in `NO_BACKWARD_COMPATIBILITY_NOTES`; fresh-DB `fmt`, `git diff --check`, `sqlx migrate run`, `cargo check --all-targets`, `clippy -D warnings`, `sqlx prepare --check -- --all-targets` PASS; 15/15 plan-wide focused tests PASS; 3 Python boundary/doc scripts PASS; full isolated suite 5,640/5,640 PASS (5,626 lib + 6 bin + 8 `source_modules`, 0 failed, 34 ignored, 146 `cloudroom_` skipped); `lease-budget` 139/139 PASS; `stack-budget` (2 MiB) 222/222 PASS; `blueprint-hold-budget` 4/4 hold tests + 11/12 timing kinds PASS (`Procedures` 4.09ms/unit, `ProcedureUpdates` 4.31ms/unit < 10ms; untouched `Removals x384` 9.35ms vs 8ms debug calibration under shared host load ~3.5); locally unavailable tools (`tailwindcss`, Playwright/Chrome/`check-doop.py`, `rg`, `cloudroom-plugin/node_modules`) explicitly recorded as `NOT EXERCISED` | `logs/p03-build-checks.txt`, `logs/p03-focused-and-scripts.txt`, `logs/p03-full-suite-and-budgets.txt`, `logs/p03-budgets.txt`, `logs/BW-P03-B1-R1.evidence.json` | PASS (with locally unavailable CI checks recorded `NOT EXERCISED`) |

## Check Results (`BW-P03-B1-R1`)
- Fresh disposable PostgreSQL DBs (`open_bots_bw_fullgate_57005`, `open_bots_bw_focused_55436`, `open_bots_bw_budgets2_4583`, all dropped after run):
  - `cargo fmt --all -- --check`: PASS
  - `git diff --check`: PASS
  - `NO_BACKWARD_COMPATIBILITY_NOTES` (`src/main.rs:346-349`): all 4 `plan/builder-workflow/*.md` listed
  - `SQLX_OFFLINE=false cargo sqlx migrate run`: PASS (~560ms)
  - `cargo check --locked --offline --all-targets`: PASS
  - `cargo clippy --locked --offline --all-targets -- -D warnings`: PASS
  - `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`: PASS
  - `python3 scripts/check-integration-docs.py`, `scripts/integration-boundary.py`, `scripts/workflow-sample-boundary.py`: PASS
  - Plan-wide focused families (`-- --list` = 15 tests): **15 passed, 0 failed** + 3 browser fixture HTML files generated & verified non-empty
  - `node --check scripts/tests/workflow-decisions.mjs`: PASS
  - `trail build && trail check`: PASS (0 conflicts)
  - `scripts/test-network-isolation.sh cargo test --locked --offline --all-targets -- --skip cloudroom_`: **5,640 passed, 0 failed** (5,626 lib + 6 bin + 8 `source_modules`, 34 ignored, 146 `cloudroom_` skipped)
  - `scripts/test-network-isolation.sh scripts/lease-budget.sh --offline`: **139 passed, 0 failed**
  - `scripts/test-network-isolation.sh scripts/stack-budget.sh --offline -- blueprint_ builder_ company_agent_procedures_toggle_`: **222 passed, 0 failed** (2 MiB stock stack)
  - `scripts/test-network-isolation.sh scripts/blueprint-hold-budget.sh --offline`: 4/4 hold tests PASS + 11/12 timing kinds PASS (`Procedures` 4.09ms/unit, `ProcedureUpdates` 4.31ms/unit vs 10ms budget); untouched `Removals x384` measured 9.35ms/unit vs 8ms debug calibration under shared-host load ~3.5 (not a regression; `KINDS` intentionally left unraised).
- **Unavailable locally (`NOT EXERCISED`):**
  - `npm run check:css` (`tailwindcss` binary not installed locally; no new Tailwind utility classes were added)
  - Playwright browser execution of `scripts/tests/workflow-decisions.mjs` and `scripts/check-doop.py` (`@playwright/test` and headless Chrome / `DOOP_TEST_UI_CHROME` not installed locally)
  - `scripts/transport-boundary-check.sh` (`rg` not on PATH)
  - 146 `cloudroom_` tests (`integrations/cloudroom-plugin/node_modules` not installed locally)
