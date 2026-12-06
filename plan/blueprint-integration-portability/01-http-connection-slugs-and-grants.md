# 01 — HTTP connection slugs and agent HTTP grants

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

No prerequisite plan. Every HTTP connection in `workflow_http_connections` carries a
company-unique, lowercase hyphenated `slug` (matching `company_mcp_connections.slug`), exposed in
Settings, agent blueprints, and `read_unit_blueprint`, and agents' HTTP tools travel in a
blueprint as `{http: ...}` grants.

Schema changes in this plan edit the single init schema
(`migrations/20260817000000_init_schema.sql`) in place; reset the database.

## Batch 01A — `HttpConnectionSlug` schema, persistence, and Settings UI

### Schema & domain
- Add a validated value object `HttpConnectionSlug` in `src/domain/entities/value_objects.rs`
  (same syntax and length bounds as `McpConnectionSlug`).
- In the init schema, add `slug text NOT NULL` to `workflow_http_connections` with a unique
  constraint `UNIQUE (company_id, slug)` and a check constraint matching `McpConnectionSlug` (no
  data backfill — the database resets cleanly).
- Extend `HttpConnection` and `HttpConnectionWrite` (`src/application/workflow/http.rs`) with
  `pub slug: HttpConnectionSlug`, and add `rename_http_slug` (or include slug updates under the
  existing optimistic-revision edit path `lock_edit_on` in
  `src/adapters/persistence/workflow/http.rs`).
- Update all `workflow_http_connections` inserts/reads/fixtures across persistence and tests to
  supply and project `slug`.

### Settings UI & API
- Update HTTP connection creation and detail forms in `src/adapters/http/` so admins/unit managers
  name each HTTP connection with a `slug` (auto-suggested from hostname in the form, editable before
  saving, validated server-side with `409 Conflict` on duplicate slug within the company).
- Display `slug` alongside `origin` in connection pickers (`agent_authoring/catalog.rs`,
  `workflow/authoring_reads.rs`) and `unit_resources` move/delete messages.

### Focused checks (Batch 01A)
- Unit & persistence tests (`http_slug_`): slug validation, company-scoped uniqueness, optimistic
  revision conflict on competing slug renames, unit-reach authority on create/rename, and HTTP
  settings form round-trip.

## Batch 01B — HTTP tool grants on agents and the `read_unit_blueprint` connection catalog

### Blueprint agent HTTP grants
- Extend `GrantSource` and `RawGrant` (`src/application/blueprint/document/mod.rs`) with
  `Http(HttpGrant)` (`{http: {connection: HttpConnectionSlug, operation: TypeName}, alias?: ...}`),
  mirroring `GrantSource::Mcp`.
- Update blueprint export (`src/adapters/persistence/blueprint.rs`,
  `src/application/blueprint/export.rs`), planner (`src/application/blueprint/plan/`), and apply
  (`src/adapters/persistence/blueprint_apply/`) to round-trip HTTP tool grants by connection slug,
  enforcing unit reach (`unit_resources::check_agent_reach_on`) and active registered operation
  checks (`workflow_http_operations.revoked_at IS NULL`).
- Update `Omission::HttpConnection` to carry `slug: HttpConnectionSlug` alongside `origin`, and
  remove `Omission::HttpTool` (existing HTTP tools now export as `{http: ...}` grants instead of
  opaque `{existing: ...}` references).
- Call out every `{http: ...}` grant in `preview::callouts` (connection slug, `access_level`,
  operation), as `mcp` grants are called out today.

### `read_unit_blueprint` connection catalog
- Extend `available_on` in `src/adapters/persistence/workflow/provisioning_blueprint_tools.rs` to
  include:
  - `http_connections`: reachable enabled HTTP connections in the unit's ancestor chain (`unit_id =
    ANY($chain)`), returning `{slug, unit, origin, access_level, operations: [{name, summary}]}`
    (bounded by `MAX_AVAILABLE_ENTRIES`, zero credentials/secrets).
  - Enriched `mcp_connections`: include `access_level` and concise operation summaries alongside
    names so Builder does not guess argument shapes.

### Focused checks (Batch 01B)
- Blueprint unit & persistence tests (`blueprint_http_grant_`, `blueprint_available_http_`): HTTP
  grant parse/plan/apply/export round-trip (re-plans to 0 operations), out-of-unit connection
  refusal, revoked/disabled connection refusal, grant callout, and `read_unit_blueprint` catalog
  bounds and zero credential leakage.

## Exit criteria

HTTP connections have company-unique slugs usable across Settings, blueprints, and
`read_unit_blueprint`; agents' HTTP tool grants export, plan, and apply by slug; and
`Omission::HttpTool` no longer exists.
