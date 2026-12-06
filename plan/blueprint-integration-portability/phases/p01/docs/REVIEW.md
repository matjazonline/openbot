# Phase `p01` Review Record

## Rounds
| Round | Date | Stage | Reviewer Model | Base / HEAD / Digest | Verdict | Notes / Findings |
| --- | --- | --- | --- | --- | --- | --- |
| `BIP-P01-B1-R1` | 2026-12-06 | batch review | Gemini 4 Neon (High) (fallback via invoke_subagent; 3p-weekly 0%) | `3a1ea719` / `3a1ea719` / `86ade06e` | CHANGES REQUESTED | `BIP-P01-B1-R1-N1`, `BIP-P01-B1-R1-F1`, `BIP-P01-B1-R1-S1` |
| `BIP-P01-B1-R2` | 2026-12-06 | correction recheck | Gemini 4 Neon (High) (fallback via invoke_subagent; 3p-weekly 0%) | `3a1ea719` / `3a1ea719` / `85dfccfa` | PASS | `BIP-P01-B1-R2-N1`, `BIP-P01-B1-R1-F1` (resolved) |

## Notes

### `BIP-P01-B1-R1-N1`
- **Identity:** Round `BIP-P01-B1-R1`, stage `batch review`, phase `p01` (`01A` + `01B`), base/HEAD `3a1ea719f1318a87e442844466ec99d64fb4d105`, verified snapshot digest `86ade06e5c62b5920041e43f5968bd74c403af0a49d796d7a207e14e01b00197` (exclusions `plan/blueprint-integration-portability/COORDINATION.md`, `plan/blueprint-integration-portability/phases/p01/docs`). Evidence manifest `logs/BIP-P01-B1-R1.evidence.json` validated (`PASS: 7, FAIL: 0, NOT EXERCISED: 0`).
- **Coordination freshness:** `COORDINATION.md` is rev `1`, identical to pinned `logs/coordination-rev1.md`; no cross-phase notices; pre-existing untracked `.trail/learnings/2026-11-24-*` and `2026-11-25-*` files untouched.
- **Inspected vs executed:** Independently inspected diffs across all 50 modified files against `plan/blueprint-integration-portability/README.md`, `01-http-connection-slugs-and-grants.md`, and applicable `AGENTS.md` files (`migrations/20260817000000_init_schema.sql`, `value_objects.rs`, `application/workflow/http.rs`, `adapters/persistence/workflow/http.rs`, `agent_authoring/catalog.rs`, `workflow/authoring_reads.rs`, `unit_resources.rs`, `adapters/http/pages/*`, `adapters/http/routes/connection_levels*`, `application/blueprint/*`, `application/ports/blueprint.rs`, `adapters/persistence/blueprint*.rs`, `provisioning_blueprint_tools.rs`, and all updated tests). Verified exhaustive `workflow_http_connections` inserts and complete removal of `Omission::HttpTool`. Verified retained evidence logs and independently executed additional affected test families against local PostgreSQL (`blueprint_tools`: 21 passed, 1 ignored -> `logs/review-blueprint-tools.txt`; `vault_authoring_http_setup`: 2 passed -> `logs/review-http-authoring.txt`; `autonomous_agent_authoring_catalog`: 2 passed -> `logs/review-agent-catalog.txt`; `a_resource_that_is_not_ready_is_refused`: 1 passed -> `logs/review-bindings.txt`).
- **Gaps / light coverage:** All core functional requirements of `01A` and `01B` are well-implemented and cleanly tested (schema check + uniqueness, concurrent slug renames, unit authority, Settings UI/API create/rename + hostname auto-suggestion, pickers, `unit_resources` message, `{http: ...}` grant parse/plan/apply/export idempotent round-trip, out-of-unit/disabled/revoked refusals, `preview::callouts`, `Omission::HttpConnection` slug+origin, `Omission::HttpTool` removal, and `read_unit_blueprint` `available_on` `http_connections` + enriched `mcp_connections` bounds/zero-secrets). One concrete gap blocks acceptance: the three new HTTP mutation routes lack cross-tenant tests using a valid foreign tenant/resource id (`BIP-P01-B1-R1-F1`), which is explicitly required by `src/adapters/http/AGENTS.md`.
- **Outcome:** CHANGES REQUESTED (`1` actionable defect: `BIP-P01-B1-R1-F1`; `1` optional suggestion: `BIP-P01-B1-R1-S1`).
- **Process lesson:** When adding new HTTP routes in `src/adapters/http/routes/`, check the existing cross-tenant test matrix (`knowledge_run_level_*` in `connection_level_tests.rs`) and extend it for every new mutation endpoint before review.

### `BIP-P01-B1-R2-N1`
- **Identity:** Round `BIP-P01-B1-R2`, stage `correction recheck`, phase `p01` (`BIP-P01-B1`), base/HEAD `3a1ea719f1318a87e442844466ec99d64fb4d105`, verified snapshot digest `85dfccfae52f6e89a84ede1ba41981302b2b064c37b22e194a9d903b88b8f406` (exclusions `plan/blueprint-integration-portability/COORDINATION.md`, `plan/blueprint-integration-portability/phases/p01/docs`). Evidence manifest `logs/BIP-P01-B1-R2.evidence.json` validated (`PASS: 3, FAIL: 0, NOT EXERCISED: 0`).
- **Coordination freshness:** `COORDINATION.md` remains rev `1`, matching pinned `logs/coordination-rev1.md`; no cross-phase notices.
- **Inspected vs executed:** Scoped strictly to the test-only delta in `src/adapters/http/routes/connection_level_tests.rs:L731–L802` (`http_slug_cross_tenant_mutations_fail_closed_with_unchanged_snapshot`) and retained R2 logs (`logs/p01-r2-test-http_slug_.txt`: 4 passed; `logs/p01-r2-test-connection_level.txt`: 12 passed; `logs/p01-r2-clippy.txt`: PASS). Confirmed all three new HTTP mutation routes (`http_create_form`, `http_rename_slug_form`, `authoring::rename_slug`) are now exercised against valid foreign company/resource ID pairs, assert `Err(AppError::NotFound(_))`, and verify `f.snapshot().await == before`.
- **Gaps / light coverage:** None remaining for phase `p01` (`BIP-P01-B1-R1-S1` deferred as optional).
- **Outcome:** **PASS** for digest `85dfccfae52f6e89a84ede1ba41981302b2b064c37b22e194a9d903b88b8f406`.

## Findings

### `BIP-P01-B1-R1-F1`
- **Classification / Severity / Category:** Actionable defect | Medium | Security boundary / test coverage (`src/adapters/http/AGENTS.md`)
- **Evidence (observed vs required):**
  - Observed: Batch `BIP-P01-B1` adds three new HTTP mutation routes in `src/adapters/http/routes/connection_levels.rs`:
    - `POST /ui/companies/{company}/http-connections` (`http_create_form`, L69, L227–L295)
    - `POST /ui/companies/{company}/http-connections/{id}/slug` (`http_rename_slug_form`, L77, L301–L345)
    - `PUT /api/companies/{company}/http-connections/{id}/slug` (`authoring::rename_slug`, L57, `src/adapters/http/routes/connection_levels/authoring.rs:L55–L73`)
  - In `src/adapters/http/routes/connection_level_tests.rs:L505–L729` (`http_slug_settings_form_api_pickers_and_unit_messages_round_trip`) and `src/adapters/http/routes/http_authoring_tests.rs`, all calls to `http_create_form`, `http_rename_slug_form`, and `authoring::rename_slug` target only the caller's own `f.company` and own connection IDs (`created_id`, `api_created.id`). None attempt a valid foreign company (`f.foreign`) or valid foreign connection id (`f.foreign_http.id`).
  - Required: `src/adapters/http/AGENTS.md:L25–L26` mandates: *"Tests must attempt a valid id belonging to another tenant for every new detail, nested, download, and mutation route."*
- **Impact:** Without cross-tenant route tests on the three new mutation endpoints (including a snapshot assertion confirming zero foreign mutation), a regression in handler-level company/id scoping on UI or JSON slug mutation routes would go undetected by the test suite.
- **Resolution history:** Open (`BIP-P01-B1-R1`). Resolved and verified in `BIP-P01-B1-R2` (`85dfccfa`): added `http_slug_cross_tenant_mutations_fail_closed_with_unchanged_snapshot` in `src/adapters/http/routes/connection_level_tests.rs:L731–L802`, exercising `http_create_form`, `http_rename_slug_form`, and `authoring::rename_slug` across foreign company/connection ID pairs with `NotFound` and unchanged-snapshot assertions; verified via `logs/p01-r2-test-http_slug_.txt` (4 passed) and `logs/p01-r2-test-connection_level.txt` (12 passed).

### `BIP-P01-B1-R1-S1`
- **Classification / Severity / Category:** Optional suggestion | Low | Maintainability (`src/AGENTS.md`)
- **Evidence:** `available_on` in `src/adapters/persistence/workflow/provisioning_blueprint_tools.rs:L374–L562` grew to ~189 lines with the added `mcp_rows` and `http_rows` queries (past the ~80-line guideline in `src/AGENTS.md`).
- **Impact:** Non-blocking; extracting the connection catalog queries into small helpers when next modifying `provisioning_blueprint_tools.rs` will keep `available_on` concise and easier to scan.
- **Resolution history:** Optional (`BIP-P01-B1-R1`).
