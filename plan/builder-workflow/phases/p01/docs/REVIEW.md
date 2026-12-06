# Phase `p01` Review Log

## Rounds

| Round | Note ID | Snapshot Digest | Evidence Manifest | Verdict |
| --- | --- | --- | --- | --- |
| `BW-P01-B1-R1` | `BW-P01-B1-R1-N1` | `6b6d461fc1b0bd7c180376937aed88264f23469a1707db7eaa1027c33e74d699` | `logs/BW-P01-B1-R1.evidence.json` (valid: 2 PASS, 0 FAIL, 0 NOT EXERCISED) | **PASS** |

---

## `BW-P01-B1-R1-N1` — Independent Audit (Reviewer B)

- **Verdict:** `PASS`
- **Review base commit:** `0bbaa083386b44b86f130d4683e46b4d4d2232a5`
- **Verified snapshot digest:** `6b6d461fc1b0bd7c180376937aed88264f23469a1707db7eaa1027c33e74d699` (recomputed via `snapshot.sh plan/builder-workflow/COORDINATION.md plan/builder-workflow/phases/p01/docs`)
- **Evidence manifest:** `plan/builder-workflow/phases/p01/docs/logs/BW-P01-B1-R1.evidence.json` validated via `check-evidence.py` (`PASS: 2, FAIL: 0, NOT EXERCISED: 0`).
- **Independent test run:** Re-executed `DATABASE_URL="postgres://$(whoami)@localhost:5432/open_bots_openbot" cargo test --locked --offline --lib -- company_agent_procedures_toggle_` — `4 passed; 0 failed` against live PostgreSQL (`logs/BW-P01-B1-R1-review-verify.txt`), confirming the 3 DB-backed tests did not silently skip.

### Requirement-by-Requirement Audit (`plan/builder-workflow/01-company-toggle.md`)

1. **Schema, domain, and persistence (`01A-1`):**
   - `migrations/20260817000000_init_schema.sql`: adds `allow_agent_procedures boolean DEFAULT false NOT NULL` in place on `public.companies` with no backfill or compatibility shim.
   - `src/domain/entities/company.rs` & `src/application/use_cases/company.rs`: adds `pub allow_agent_procedures: bool` to `Company` (with `#[serde(default)]`) and `CompanyWrite` (default `false`).
   - `src/adapters/persistence/company.rs`: updates `CompanyDb`, `From<CompanyDb> for Company`, `ACCESSIBLE_COMPANY_COLUMNS`, `create`, `get_by_id`, `get_by_slug`, `list_by_user_id`, `update`, and `update_for_user` across every SQL column list.
   - `src/adapters/persistence/test_support.rs` (`insert_company_with_owner`) exercises DB `DEFAULT false` and projects `allow_agent_procedures`; `src/application/use_cases/company_test_support.rs` (`MockCompanyPersistence`) persists the field on `create` and `update`/`update_for_user`.

2. **Owner-only write authority & preservation across all update paths (`01A-2`):**
   - `CompanyUseCases::update_company_for_user` enforces `owned_company(...)` before writing, and `PostgresPersistence::update_for_user` enforces `WHERE id = $6 AND user_id = $7` as defense in depth.
   - `src/adapters/http/routes/company.rs`: both `PUT /companies/{id}` (`update_company`) and `PUT /api/companies/{id}` (`update_company_json`) load `owned_company` and use `write_preserving(&stored)` so omitting `allow_agent_procedures` cannot accidentally wipe the stored flag.
   - `src/adapters/http/pages/companies.rs`: classic `company_edit_fragment` includes `<input type="hidden" name="allow_agent_procedures" value="{allow_agent_procedures}">`.
   - `src/adapters/http/routes/ui_companies.rs`: `PUT /ui/companies/{company_id}` enforces `owned_company` before writing; non-owners receive the repo's standard `404 NotFound` write refusal and read-only Settings view.
   - `src/adapters/http/routes/onboarding.rs`: uses `..CompanyWrite::default()` (`allow_agent_procedures: false`).

3. **Company Settings UI (`01A-3`):**
   - `src/adapters/http/pages/company_settings.rs`: renders a dedicated checkbox section (`name="allow_agent_procedures" value="true"`) with exact label `"Allow Agent Builder to author YAML procedures"` and clear helper text covering default-off behavior, full visibility at blueprint approval, and paused-by-default bindings for Builder-authored/changed procedures.
   - `src/adapters/http/routes/ui_companies.rs`: `CompanyForm.allow_agent_procedures: Option<String>` (`#[serde(default)]`) maps omitted -> `false` and `"true"` / `"on"` -> `true`, coexisting safely with `#[serde(flatten)] connection_fields`.
   - Rejected form recovery: `SubmittedCompany::draft()` carries `allow_agent_procedures` into `company_settings_body` (`pane.draft.cloned().unwrap_or(stored)`) while omitting API keys (`CompanyModelConnectionDraft` carries no credential field).
   - Non-owner view (`editable: false`): renders `"Only the company owner can edit these settings."` with no toggle input.

4. **`read_unit_blueprint` capability flag (`01A-4`):**
   - `available_on` in `src/adapters/persistence/workflow/provisioning_blueprint_tools.rs` reads `allow_agent_procedures` live from `companies` and emits `"capabilities": { "allow_agent_procedures": allow_agent_procedures }` beside `models`, `skills`, `mcp_connections`, `http_connections`, `templates`, `procedures`, `roles`, and `truncated`.
   - `tools::read_result` passes `available` through unchanged.

5. **Focused tests (`company_agent_procedures_toggle_`):**
   - `company_agent_procedures_toggle_defaults_false_and_enforces_owner_only` (persistence + use cases): real Postgres, verifies default `false`, non-owner admin/member refusal with zero write, owner `false -> true -> false` via `get_by_id` and `company_access`.
   - `company_agent_procedures_toggle_http_routes_enforce_owner_only_and_preserve_classic_rename` (HTTP routes): real Postgres `Fixture`, verifies non-owner admin/lead/member refusal on both `/companies/{id}` and `/api/companies/{id}`, owner toggle `false -> true -> false`, hidden input on classic edit form, and preservation of `true` when classic rename omits the field.
   - `company_agent_procedures_toggle_ui_form_and_rejected_recovery` (UI rendering & form parsing): verifies exact label/helper text, unchecked/checked form mapping, rejected recovery preserving checked toggle without echoing API keys, and non-owner read-only view.
   - `company_agent_procedures_toggle_read_unit_blueprint_reflects_live_value` (runtime tool E2E): runs full `AgentRuntime` + scripted LLM calling `read_unit_blueprint`, confirming live `false -> true -> false` propagation beside `http_connections` and `mcp_connections`.

### Findings

None (no blocking defects).

### Non-Blocking Suggestions

- **`S1` (optional test depth):** `company_agent_procedures_toggle_ui_form_and_rejected_recovery` tests `SubmittedCompany` and `pages::company_edit_pane` directly rather than dispatching an `application/x-www-form-urlencoded` body through `ui_companies::router()` (`PUT /ui/companies/{company_id}`), and only checks rejected recovery in the `stored=false -> checked` direction (not `stored=true -> unchecked`, though both flow through `pane.draft.cloned().unwrap_or(stored)`). Not blocking; can be folded into later HTTP/browser verification if desired.
- **`S2` (plan housekeeping for final phase):** Before closing the full `builder-workflow` plan in Phase `p03`, ensure `plan/builder-workflow/*.md` paths are added to `NO_BACKWARD_COMPATIBILITY_NOTES` in `src/main.rs` per root `AGENTS.md`.
