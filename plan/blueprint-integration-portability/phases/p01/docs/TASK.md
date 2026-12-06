# Phase `p01` Task Record — HTTP connection slugs and agent HTTP grants

## Metadata
- **Plan:** `blueprint-integration-portability` (`/Users/mac02/dev/openbot/plan/blueprint-integration-portability/README.md`)
- **Phase ID:** `p01`
- **Source requirements:** `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/01-http-connection-slugs-and-grants.md`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/phases/p01/docs`
- **Root / Author (A):** conversation `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4`, Gemini 4 Neon (High) (confirmed via session settings)
- **Reviewer (B):** conversation `5941b6a0-1b01-4b3f-b14d-c653f3cca243`, fallback Gemini 4 Neon (High) via `invoke_subagent` (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`) because `agy usage --json` at 2026-12-06T10:39Z reported `Claude and GPT models` `3p-weekly` = `0%` (`remaining_fraction: 0`, resets `2026-12-12T12:10:26Z`), `3p-5h` = `disabled` (`remaining_fraction: 0.882`).
- **Context handling:** Antigravity host-default auto-compaction (~512k); no 75% auto-compaction override available.
- **Worktree / branch:** `/Users/mac02/dev/openbot`, branch `main`
- **Starting commit / review base:** `3a1ea719f1318a87e442844466ec99d64fb4d105`
- **Current HEAD / digest:** `3a1ea719f1318a87e442844466ec99d64fb4d105` / `85dfccfae52f6e89a84ede1ba41981302b2b064c37b22e194a9d903b88b8f406`
- **Snapshot exclusions:** `plan/blueprint-integration-portability/COORDINATION.md`, `plan/blueprint-integration-portability/phases/p01/docs`
- **Preserved pre-existing changes:**
  - `.trail/learnings/2026-11-24-customer-and-prospect-records-need-a-mac02.md`
  - `.trail/learnings/2026-11-24-prospect-records-and-campaign-tracking-belong-mac02.md`
  - `.trail/learnings/2026-11-25-customer-records-and-the-visitor-cookie-mac02-2.md`
  - `.trail/learnings/2026-11-25-customer-records-and-the-visitor-cookie-mac02.md`
- **Prerequisites:** None.
- **Plan coordination:** `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/COORDINATION.md` (last checked rev `1`; applicable notices: none).
- **Resources:** Local PostgreSQL (`open_bots_openbot` / `open_bots_openbot_test` via `.env`, plus `own_database()` where needed).
- **Status:** `accepted in phase` (`BIP-P01-B1-R2` PASS for digest `85dfccfae52f6e89a84ede1ba41981302b2b064c37b22e194a9d903b88b8f406`, note `BIP-P01-B1-R2-N1`; `BIP-P01-B1-R1-F1` resolved; Reviewer B `5941b6a0-1b01-4b3f-b14d-c653f3cca243` terminated at phase boundary).

## Scope & Decisions (`BIP-P01-B1`)
1. **`HttpConnectionSlug` value object (`src/domain/entities/value_objects.rs`):**
   - `string_newtype!(HttpConnectionSlug)` with `MAX_CHARS = 100` (matching `company_mcp_connections_slug_check`), validated via `HttpConnectionSlug::parse(&str)` (trimmed, 1..=100 chars, lowercase ASCII letters/digits and inner hyphens, neither leading nor trailing, and matching `validate_slug(..., SlugKind::HttpConnectionSlug)` or no reserved suffixes? Wait: let's match `SkillSlug::parse` syntax `^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$` + length `1..=100` and helper `HttpConnectionSlug::suggest_from_origin(&HttpOrigin)` for UI/tests!).
   - In `migrations/20260817000000_init_schema.sql`, add `slug text NOT NULL` to `workflow_http_connections`, `CONSTRAINT workflow_http_connections_slug_check CHECK (((length(slug) >= 1) AND (length(slug) <= 100) AND (slug = lower(slug)) AND (slug ~ '^[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$'::text)))`, and `UNIQUE (company_id, slug)` (`workflow_http_connections_company_id_slug_key`).
2. **Persistence & application (`src/application/workflow/http.rs`, `src/adapters/persistence/workflow/http.rs`):**
   - Add `pub slug: HttpConnectionSlug` to `HttpConnection` and `HttpConnectionWrite`.
   - Add `rename_http_slug(&self, company, actor, id, revision, slug)` to `HttpConnections` using `lock_edit_on` (enforcing unit management authority and optimistic revision check) and mapping unique constraint `23505` on `workflow_http_connections_company_id_slug_key` to `AppError::Conflict` (`409 Conflict`) on both `create_http` and `rename_http_slug`.
   - Update all `workflow_http_connections` SQL queries, fixtures, and test inserts to supply and project `slug`.
3. **Settings UI, API, pickers & messages:**
   - API `POST /api/companies/{company}/http-connections` accepts `slug: HttpConnectionSlug` (validated server-side, `409 Conflict` on duplicate slug) and `PUT /api/companies/{company}/http-connections/{id}/slug` (with `expected_revision` and `slug`) renames the slug.
   - UI `/ui/companies/{company}/http-connections` adds an "Add HTTP connection" form (`POST /ui/companies/{company}/http-connections`) with `origin`, `slug` (auto-suggested from hostname via small progressive-enhancement script, editable before saving), and `unit_id` picker; lists each connection with `slug` and `origin`.
   - UI `/ui/companies/{company}/http-connections/{id}` displays `slug` and `origin` and provides a slug rename form (`POST /ui/companies/{company}/http-connections/{id}/slug`) with `expected_revision` and `slug`, showing clear error feedback on invalid/duplicate/stale revision.
   - Connection pickers (`agent_authoring/catalog.rs`, `workflow/authoring_reads.rs`) display `slug` alongside `origin` (e.g. `slug (origin)`), and `unit_resources::owned_resources_on` / move messages include `slug` alongside `origin`.
4. **Blueprint agent HTTP grants & omissions:**
   - Add `HttpGrant { connection: HttpConnectionSlug, operation: TypeName }` and `GrantSource::Http(HttpGrant)` to `src/application/blueprint/document/mod.rs` (`RawGrant` gains `http: Option<HttpGrant>`).
   - Update `Omission::HttpConnection` to carry `{ unit: DepartmentSlug, slug: HttpConnectionSlug, origin: String }`, and remove `Omission::HttpTool` across document, canonical, export, UI `omission_words`, and tests.
   - Update `PlanNames`, `PlanInputs`, `HttpConnectionRecord` (including `id`, `slug`, `unit`, `access_level`, `operations`), `BindingRecord::Http` (carrying `connection: HttpConnectionSlug`, `operation: TypeName`, `connection_id: Uuid`, `connection_unit: Option<DepartmentId>`), and `ResolvedTool::Http { alias, connection, operation }` so blueprint export -> plan -> apply round-trips HTTP tool grants by slug!
   - Enforce unit reach (`unit_resources::check_agent_reach_on` during apply via `AgentToolChoice::Http` + planner `self.reached`), enabled connection check, and active registered operation check (`workflow_http_operations.revoked_at IS NULL`).
   - Update `preview::callouts` so every `{http: ...}` grant is called out with connection slug, `access_level`, and operation (and also enrich `{mcp: ...}` or keep existing tool callout alongside explicit HTTP grant callout).
5. **`read_unit_blueprint` connection catalog (`src/adapters/persistence/workflow/provisioning_blueprint_tools.rs`):**
   - Extend `available_on` with `http_connections`: reachable enabled HTTP connections in the unit's ancestor chain (`unit_id = ANY($chain)`), returning `{slug, unit, origin, access_level, operations: [{name, summary}]}`, bounded by `MAX_AVAILABLE_ENTRIES`, zero credentials/secrets.
   - Enrich `mcp_connections` in `available_on`: include `access_level` and concise operation summaries `{name, summary}` (derived from operation description/input_schema keys, bounded, zero secrets) alongside existing fields.

## Acceptance Mapping
| Criterion / source | Production path and case | Decisive assertion | Actual check / evidence | Status |
| --- | --- | --- | --- | --- |
| 01A-1: `HttpConnectionSlug` validation & DB constraint | `HttpConnectionSlug::parse` + `workflow_http_connections` CHECK & `UNIQUE (company_id, slug)` | Valid lowercase hyphenated slugs (1..=100) accepted; uppercase/leading-trailing hyphen/empty/>100 rejected; duplicate `(company_id, slug)` returns `409 Conflict` while same slug in another company succeeds; invalid raw SQL fails with `23514` | `http_slug_parse_and_suggest_match_column_bounds`, `http_slug_company_uniqueness_competing_renames_and_unit_authority` (`logs/p01-test-http_slug_.txt`) | PASS |
| 01A-2: Competing slug renames & unit authority | `HttpConnections::rename_http_slug` via `lock_edit_on` | Two concurrent renames on same revision (`tokio::join!`) have exactly one winner (`Ok`, revision+1) and one `Conflict`; manager of unit A gets `NotFound` on unit B create/rename and succeeds on unit A | `http_slug_company_uniqueness_competing_renames_and_unit_authority` (`logs/p01-test-http_slug_.txt`) | PASS |
| 01A-3: Settings UI & API + pickers + unit_resources | `/ui/companies/{c}/http-connections`, `/api/.../http-connections`, `agent_authoring/catalog.rs`, `workflow/authoring_reads.rs`, `unit_resources.rs` | Catalog renders `data-input="origin-slugify"` + `data-input="slug-edited"`; UI create redirects `303`, duplicate returns `409`, detail rename updates & stale returns `409`; JSON API create/rename & 409; pickers and `owned_resources_on` show `slug (origin)` | `http_slug_settings_form_api_pickers_and_unit_messages_round_trip`, `unit_resource_schema_delete_names_what_to_move_and_teardown_keeps_working` (`logs/p01-test-http_slug_.txt`, `logs/p01-test-unit_resource_.txt`) | PASS |
| 01B-1: Blueprint `{http: ...}` grant parse/plan/apply/export | `document`, `parse`, `export`, `plan`, `blueprint_apply`, `Omission` | Export -> plan -> apply -> export -> re-plan yields 0 operations; `Omission::HttpTool` removed; `Omission::HttpConnection` carries `slug` + `origin` | `blueprint_http_grant_export_plan_apply_round_trip_and_enforcement`, `blueprint_export_*`, `blueprint_plan_*`, `blueprint_apply_*`, `blueprint_journey*` (`logs/p01-test-blueprint_http_grant_.txt`, `logs/p01-test-blueprint_export_.txt`) | PASS |
| 01B-2: HTTP grant enforcement & preview callouts | `plan/agents.rs`, `blueprint_apply/agents.rs`, `preview::callouts` | Out-of-unit, disabled, unknown slug, or revoked operation refused with exact field path; `preview::callouts` names connection slug, `access_level`, and operation | `blueprint_http_grant_parse_plan_callouts_and_refusals`, `blueprint_http_grant_export_plan_apply_round_trip_and_enforcement` (`logs/p01-test-blueprint_http_grant_.txt`) | PASS |
| 01B-3: `read_unit_blueprint` `available_on` catalog | `provisioning_blueprint_tools::available_on` via real `read_unit_blueprint` tool call | Returns `http_connections` (`slug, unit, origin, access_level, operations: [{name, summary}]`) in ancestor chain (excluding disabled/sibling/revoked), enriched `mcp_connections` with `access_level` and operation summaries, truncates cleanly at `MAX_AVAILABLE_ENTRIES` with `"http_connections"` in `truncated`, zero secret/envelope leakage | `blueprint_available_http_catalog_reach_bounds_and_zero_secrets` (`logs/p01-test-blueprint_available_http_.txt`) | PASS |

## Contract Impact
| Changed contract / value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations / disposition | Focused checks |
| --- | --- | --- | --- |
| `workflow_http_connections.slug` | `migrations/20260817000000_init_schema.sql`, `workflow/http.rs`, all SQL inserts/fixtures across `src/adapters/persistence/` & `src/adapters/http/` | Update all inserts/selects/projections; reset dev & test DBs; regenerate `.sqlx/` | `http_slug_`, `workflow_http_`, `unit_resource_` |
| `HttpConnection` / `HttpConnectionWrite` / `HttpConnections` trait | `application/workflow/http.rs`, `adapters/persistence/workflow/http.rs`, `adapters/http/routes/connection_levels*`, `adapters/http/pages/connection_levels.rs`, tests | Add `slug` field and `rename_http_slug`; update all struct literals and trait impls | `http_slug_`, `connection_level_` |
| `GrantSource::Http`, `Omission::HttpConnection`, removal of `Omission::HttpTool` | `blueprint/document`, `canonical.rs`, `parse.rs`, `export.rs`, `plan/`, `preview.rs`, `operation.rs`, `ports/blueprint.rs`, `adapters/persistence/blueprint*.rs`, `adapters/http/pages/company_departments/blueprint.rs` | Exhaustive match updates; update export/plan/apply tests & UI omission wording | `blueprint_http_grant_`, `blueprint_export_`, `blueprint_plan_`, `blueprint_apply_` |
| `available_on` JSON shape (`http_connections`, enriched `mcp_connections`) | `adapters/persistence/workflow/provisioning_blueprint_tools.rs`, `blueprint_tool_runtime_tests.rs` | Keep bounded by `MAX_AVAILABLE_ENTRIES` and `MAX_BLUEPRINT_RESULT_BYTES`; zero secret fields | `blueprint_available_http_` |

## Check Results
- Evidence manifest: `logs/BIP-P01-B1-R1.evidence.json` (validated with `check-evidence.py --expect-artifact 86ade06e5c62b5920041e43f5968bd74c403af0a49d796d7a207e14e01b00197`, 7 PASS, 0 FAIL, 0 NOT EXERCISED).
- `cargo fmt --all -- --check` & `git diff --check`: PASS
- `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`: PASS (`logs/p01-sqlx-check.txt`)
- `cargo clippy --locked --offline --all-targets -- -D warnings`: PASS (`logs/p01-clippy.txt`)
- Focused tests (local PostgreSQL `open_bots_openbot_test` + `own_database`):
  - `http_slug_`: 3 listed, 3 passed (`logs/p01-test-http_slug_.txt`)
  - `blueprint_http_grant_`: 2 listed, 2 passed (`logs/p01-test-blueprint_http_grant_.txt`)
  - `blueprint_available_http_`: 1 listed, 1 passed (`logs/p01-test-blueprint_available_http_.txt`)
  - `blueprint_export_`: 12 listed, 12 passed (`logs/p01-test-blueprint_export_.txt`)
  - `blueprint_plan_`: 56 listed, 56 passed (`logs/p01-test-blueprint_plan_.txt`)
  - `blueprint_apply_`: 25 listed, 20 passed, 5 ignored (`logs/p01-test-blueprint_apply_.txt`)
  - `unit_resource_`: 38 listed, 38 passed (`logs/p01-test-unit_resource_.txt`)
  - `connection_level`: 11 listed, 11 passed (`logs/p01-test-connection_level.txt`)
  - `workflow_http_`: 27 listed, 27 passed (`logs/p01-test-workflow_http_.txt`)
- Round `BIP-P01-B1-R2` (test-only correction for `BIP-P01-B1-R1-F1`, digest `85dfccfae52f6e89a84ede1ba41981302b2b064c37b22e194a9d903b88b8f406`):
  - Evidence manifest: `logs/BIP-P01-B1-R2.evidence.json` (validated with `check-evidence.py`, 3 PASS, 0 FAIL, 0 NOT EXERCISED).
  - Changed file: `src/adapters/http/routes/connection_level_tests.rs` (added `http_slug_cross_tenant_mutations_fail_closed_with_unchanged_snapshot`, zero production/SQL/doc edits).
  - `cargo clippy --locked --offline --all-targets -- -D warnings`: PASS (`logs/p01-r2-clippy.txt`)
  - `http_slug_`: 4 listed, 4 passed (`logs/p01-r2-test-http_slug_.txt`)
  - `connection_level`: 12 listed, 12 passed (`logs/p01-r2-test-connection_level.txt`)
