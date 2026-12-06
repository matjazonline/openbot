# Phase `p01` Task Record — Company toggle for agent-authored procedures

## Metadata
- **Plan:** `builder-workflow` (`/Users/mac02/dev/openbot/plan/builder-workflow/README.md`)
- **Phase ID:** `p01`
- **Source requirements:** `/Users/mac02/dev/openbot/plan/builder-workflow/01-company-toggle.md`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/builder-workflow/phases/p01/docs`
- **Root / Author (A):** conversation `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4`, Gemini 4 Neon (High)
- **Reviewer (B):** `04905140-49d0-475d-baf0-2ef01daf39d6` (`TypeName: "reviewer"`, Gemini 4 Neon High fallback — `Claude and GPT models` `3p-weekly` at `0%` remaining; terminated cleanly at phase boundary)
- **Context handling:** Antigravity host-default auto-compaction (~512k); no 75% auto-compaction override available.
- **Worktree / branch:** `/Users/mac02/dev/openbot`, branch `main`
- **Starting commit / review base:** `0bbaa083386b44b86f130d4683e46b4d4d2232a5`
- **Current HEAD / digest:** `6b6d461fc1b0bd7c180376937aed88264f23469a1707db7eaa1027c33e74d699` (`BW-P01-B1-R1`)
- **Snapshot exclusions:** `plan/builder-workflow/COORDINATION.md`, `plan/builder-workflow/phases/p01/docs`
- **Preserved pre-existing changes:**
  - `.trail/learnings/2026-11-24-customer-and-prospect-records-need-a-mac02.md`
  - `.trail/learnings/2026-11-24-prospect-records-and-campaign-tracking-belong-mac02.md`
  - `.trail/learnings/2026-11-25-customer-records-and-the-visitor-cookie-mac02-2.md`
  - `.trail/learnings/2026-11-25-customer-records-and-the-visitor-cookie-mac02.md`
- **Prerequisites:** `blueprint-integration-portability` landed in `0bbaa083386b44b86f130d4683e46b4d4d2232a5`.
- **Plan coordination:** `/Users/mac02/dev/openbot/plan/builder-workflow/COORDINATION.md` (last checked rev `1`, pinned at `logs/coordination-rev1.md`).
- **Status:** `accepted in phase` (`BW-P01-B1-R1` explicit **PASS** via `BW-P01-B1-R1-N1`; digest `6b6d461fc1b0bd7c180376937aed88264f23469a1707db7eaa1027c33e74d699` verified unchanged).

## Acceptance Mapping (Verification Plan for `BW-P01-B1`)
| Criterion / source | Production path and case | Decisive assertion | Actual check / evidence | Status |
| --- | --- | --- | --- | --- |
| 01A-1: Schema & domain default | `migrations/20260817000000_init_schema.sql`, `src/domain/entities/company.rs`, `src/adapters/persistence/company.rs`, `src/application/use_cases/company.rs` | New companies default `allow_agent_procedures` to `false`; `sqlx prepare --check` passes | `logs/p01-build-checks.txt`, `logs/p01-focused-tests.txt` (`company_agent_procedures_toggle_defaults_false_and_enforces_owner_only`) | PASS |
| 01A-2: Owner-only authority | `CompanyUseCases::update_company_for_user`, `src/adapters/http/routes/company.rs`, `src/adapters/http/routes/ui_companies.rs`, `src/adapters/http/pages/companies.rs` | Owner toggles `false -> true -> false`; non-owner admin/lead/member refused with zero write; classic rename preserves stored toggle | `logs/p01-focused-tests.txt` (`company_agent_procedures_toggle_defaults_false_and_enforces_owner_only`, `company_agent_procedures_toggle_http_routes_enforce_owner_only_and_preserve_classic_rename`) | PASS |
| 01A-3: Company Settings UI & rejected form recovery | `src/adapters/http/pages/company_settings.rs`, `src/adapters/http/routes/ui_companies.rs` | Renders label "Allow Agent Builder to author YAML procedures" + helper text; rejected form submissions preserve submitted toggle state cleanly without leaking API keys; non-owner sees read-only view | `logs/p01-focused-tests.txt` (`company_agent_procedures_toggle_ui_form_and_rejected_recovery`) | PASS |
| 01A-4: `read_unit_blueprint` capability flag | `available_on` in `src/adapters/persistence/workflow/provisioning_blueprint_tools.rs` | Emits `capabilities: {allow_agent_procedures: bool}` reflecting live toggle `false -> true -> false` beside connection catalog | `logs/p01-focused-tests.txt` (`company_agent_procedures_toggle_read_unit_blueprint_reflects_live_value`) | PASS |

## Check Results
- Evidence manifest: `logs/BW-P01-B1-R1.evidence.json` (validated via `check-evidence.py`).
- `cargo fmt --all -- --check`, `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`, `cargo clippy --locked --offline --all-targets -- -D warnings`: PASS (`logs/p01-build-checks.txt`).
- Focused tests: `LIST company_agent_procedures_toggle_: 4 tests`; 8 passed, 0 failed in 6.98s (`logs/p01-focused-tests.txt`).
