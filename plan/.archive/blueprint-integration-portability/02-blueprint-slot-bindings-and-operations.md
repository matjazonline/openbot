# 02 — Blueprint slot bindings and publish-time operations (Option 1)

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on [01-http-connection-slugs-and-grants.md](01-http-connection-slugs-and-grants.md).
Implements **Option 1** across the entire Blueprint pipeline (for a person's blueprints here, and
for agent blueprints once [builder-workflow](../builder-workflow/README.md) enables them):

- Workflow YAML `source` continues declaring abstract resource slots (`resources: [{slot, kind}]`).
- `ProcedureSpec` declares publish-time HTTP/MCP operation selections by connection slug.
- `BindingSpec` declares runtime `resources:` mapping each workflow slot to a live HTTP/MCP
  connection slug.
- Export → plan → apply round-trips cleanly with zero operations and closes
  `Omission::BindingResources` for HTTP and MCP slots.

## Batch 02A — Blueprint document contract (`ProcedureSpec.operations` & `BindingSpec.resources`)

### Document schema (`src/application/blueprint/document/`)
- Extend `ProcedureSpec` (`bindings.rs`) with an optional `operations: Option<Vec<ProcedureOperationSpec>>`:
  ```yaml
  procedures:
    - id: 0195c8e2-...
      title: Sync invoice
      description: Fetches invoice status before drafting a reply.
      operations:
        - slot: billing
          http: { connection: stripe, operation: invoices.get }
        - slot: crm
          mcp: { connection: hubspot, operation: contacts.lookup }
      source: |
        # Workflow YAML v1 declaring slots `billing` (http) and `crm` (mcp)
  ```
  - Enforce `#[serde(deny_unknown_fields)]`, exactly one of `http` or `mcp` per entry, unique
    `(slot, operation)` pairs, and deterministic canonical ordering (sorted by `(slot, kind,
    connection, operation)`) so digests and diffs are stable.
  - Note: for `http`, `slot` may be `Option<ResourceName>` matching `HttpPublicationSelection.slot`;
    for `mcp`, `slot` is required matching `McpPublicationSelection.slot`.
- Extend `BindingSpec` (`bindings.rs`) with `resources: Option<BTreeMap<ResourceName, ConnectionRef>>`:
  ```yaml
  desks:
    - slug: billing-eu
      bindings:
        - procedure: { id: 0195c8e2-... }
          resources:
            billing: { http: stripe-eu }
            crm: { mcp: hubspot-eu }
  ```
  - Explicit `{http: <slug>}` / `{mcp: <slug>}` (or typed `ConnectionRef` enum) avoids ambiguity
    if a company has both an HTTP connection and an MCP connection with the same slug, and lets
    parse/plan validate slot `kind` compatibility immediately.
  - Absence of `resources` means "leave unchanged" on updates and "empty map" on creates (matching
    Blueprint v1 omission semantics; explicit `null` remains refused).
- Update `parse.rs` bounds: cap `MAX_PROCEDURE_OPERATIONS` (e.g., 32 per procedure) and
  `MAX_BINDING_RESOURCES` (e.g., 16 per binding) to keep plans within memory and latency budgets.

### Focused checks (Batch 02A)
- Pure parser & canonicalization tests (`blueprint_doc_operations_`, `blueprint_doc_resources_`):
  valid YAML/JSON round-trip, rejection of `null`, rejection of both `http` and `mcp` on one entry,
  duplicate `(slot, operation)` refusal, and canonical digest stability regardless of input order.

## Batch 02B — Publish-time selection resolution, compilation, and metadata persistence

### Persist selection metadata for lossless export
- Today `workflow_versions` freezes the compiled `PublishedBundle`, whose `ToolSnapshot`s carry
  the slot name and operation name but not the connection they were captured from
  (`http_publication::capture_on` overwrites `contract.connection` with the slot). Export cannot
  rebuild `ProcedureSpec.operations` from the bundle alone.
- Add two normalized child tables to the init schema
  (`migrations/20260817000000_init_schema.sql`, edited in place; reset the database), one per
  selection type (mirroring `HttpPublicationSelection` and `McpPublicationSelection`), so renaming
  a connection's `slug` projects the current slug on export with no stale strings:
  ```sql
  workflow_version_http_selections (
    company_id     uuid     NOT NULL,
    version_id     uuid     NOT NULL,  -- FK (company_id, version_id) → workflow_versions(company_id, id) ON DELETE CASCADE
    position       smallint NOT NULL,  -- canonical order of ProcedureSpec.operations
    slot_name      text     NULL,      -- HttpPublicationSelection.slot is optional
    connection_id  uuid     NULL,      -- FK (company_id, connection_id) → workflow_http_connections(company_id, id)
                                       --    ON DELETE SET NULL (connection_id)
    operation_name text     NOT NULL,
    PRIMARY KEY (company_id, version_id, position)
  )
  workflow_version_mcp_selections (
    company_id     uuid     NOT NULL,
    version_id     uuid     NOT NULL,  -- FK as above, ON DELETE CASCADE
    position       smallint NOT NULL,
    slot_name      text     NOT NULL,  -- McpPublicationSelection.slot is required
    connection_id  uuid     NULL,      -- FK (company_id, connection_id) → company_mcp_connections(company_id, id)
                                       --    ON DELETE SET NULL (connection_id)
    tool_name      text     NOT NULL,
    PRIMARY KEY (company_id, version_id, position)
  )
  ```
- `connection_id` records only where the operation's contract was captured; it is not a runtime
  binding (`BindingConfiguration.resources` stays the runtime mapping). A published version never
  blocks deleting a connection: the selection row stays and its `connection_id` becomes `NULL`.
  The column-list form `ON DELETE SET NULL (connection_id)` keeps `company_id` intact (the init
  schema already uses this form).
- **Soft-deleted MCP connections.** `delete_mcp_connection` soft-deletes (`deleted_at` set, slug
  freed for reuse), so the FK does not fire for MCP. Export must treat a selection whose
  connection has `deleted_at IS NOT NULL` exactly like a `NULL` one and never join it to a slug a
  newer connection may now hold. HTTP connections have no delete path today; one added later
  hard-deletes and `SET NULL` covers it.
- **Export of a selection without a live connection:** the procedure is left out of the document
  (its bindings still name it by id, as `procedure_left_out` does), and `omitted` lists a new
  `Omission::ProcedureOperation { procedure, slot, operation }` naming the operation whose
  connection is gone. Every `Omission` consumer (export docs table, sandbox clone outcomes) gets
  the new variant.

### One owner for saved selections: the shared publish path
Every publisher saves selections the same way, so a procedure exports its `operations` whoever
published it. Today the workflow editor passes selections only to its publication directories
(`routes/workflows/definitions.rs` `publish_draft` → `engine.definitions(http, mcp)`) and nothing
stores them.

- Capture reports where each snapshot came from: `http_publication::capture_on` and
  `mcp_publication`'s capture return the resolved selections (connection id, slot, operation)
  alongside the `ToolSnapshot`s, carried in `PublicationDependencies`.
- `PublishedCommand` — built by both `DefinitionService::publish` (editor) and
  `provisioned_publication` (blueprint, template copy) — carries those selections, and
  `definitions::publish_on` writes both selection tables in the same transaction as the version.
  No publisher writes them itself.
- An idempotent replay of an existing publication writes nothing; its rows already belong to that
  version.
- Template copies and responders select no operations and write no rows.

### Wire `carried_procedure_on` and `publish_procedure_on`
- Extend `CarriedSource` (`src/application/ports/blueprint.rs`) with `operations: Vec<ProcedureOperationSpec>`.
- In `src/adapters/persistence/workflow/provisioning_blueprint.rs`:
  - Resolve each `ProcedureOperationSpec` by `(company_id, slug)` to `HttpPublicationSelection` or
    `McpPublicationSelection` (refusing unknown slugs, disabled/not-ready connections, or
    connections outside the procedure's managing unit reach with typed `CarriedDiagnostic`s
    pointing to `unit.procedures[<id>].operations[<i>]`).
  - Pass resolved selections into `http::capture_on` and `mcp::capture_on` inside
    `procedure_bundle_on` (reusing the exact same `ToolPublicationDirectory` checks that the
    workflow editor uses — including `check_definition_reach_on` and `revoked_at IS NULL`).
  - `procedure_bundle_on` captures with the resolved selections, and `publish_procedure_on` passes
    them through `provisioned_publication` into the `PublishedCommand`, so
    `definitions::publish_on` saves them as it does for the editor (above).
- Update `CarriedBundle` to also carry `resource_requirements: Vec<ResourceRequirement>` (slot name
  + expected `kind`: `http` / `mcp`) instead of only `resources: bool`, so the planner can verify
  that every `BindingSpec.resources` entry matches the bound procedure's declared slots and kinds.

### Focused checks (Batch 02B)
- Persistence & compilation tests (`blueprint_carried_operations_`):
  - HTTP operation selection compiles, publishes, and executes a real `http.request` step against a
    local test server.
  - MCP operation selection compiles, publishes, and executes a real `mcp.call` step against a
    local test MCP server.
  - Unknown slug, revoked operation, disabled/not-ready connection, or out-of-unit connection
    refuses `plan` with a clear field path and writes zero rows.
  - Unchanged carried procedure (same title, description, source, and operations) plans 0
    operations.
  - Schema test: deleting a captured connection row (SQL `DELETE`, since the product has no HTTP
    delete path yet) succeeds, sets the selection's `connection_id` to `NULL`, and keeps the
    version and its `company_id`.
  - A procedure published in the workflow editor with one HTTP and one MCP selection saves both
    rows; a replayed publish command writes none.

## Batch 02C — Runtime `BindingSpec.resources`, planner validation, and export round-trip

### Planning & applying `BindingSpec.resources`
- Extend `Operation::CreateBinding` and `BindingChanges` (`src/application/blueprint/operation.rs`)
  with resolved `resources: BTreeMap<ResourceName, RuntimeResourceId>` (and human-readable slug
  metadata for `preview::callouts`).
- In `src/application/blueprint/plan/bindings.rs`:
  - Verify every required workflow resource slot (`http` / `mcp`) has a matching entry in
    `BindingSpec.resources` (refusing missing slots, unknown extra slots, or kind mismatches like
    binding an HTTP connection to an `mcp` slot).
  - Verify the referenced connection slug exists, is enabled/ready, and is within the **desk's
    unit reach** (unit or ancestor).
  - Record resource diffs on `UpdateBinding` when a slot is re-pointed to another connection slug
    (e.g., `stripe-eu` → `stripe-us`).
- In `src/adapters/persistence/blueprint_apply/` (`provisioning_blueprint.rs`):
  - Pass the resolved `BTreeMap<ResourceName, RuntimeResourceId>` into `BindingService::configure`
    (existing `BindingConfiguration.resources` path — enforces `authorize_use_on` and
    `check_connection_unit_on` inside the apply transaction).
- Update `src/adapters/persistence/blueprint.rs` and `src/application/blueprint/export.rs`:
  - Export `ProcedureSpec.operations` from `workflow_version_http_selections` and
    `workflow_version_mcp_selections` joined to live connection slugs (a `NULL` or soft-deleted
    connection leaves the procedure out with `Omission::ProcedureOperation`, 02B).
  - Export `BindingSpec.resources` from `workflow_binding_configurations` joined to live HTTP/MCP
    connection slugs.
  - Keep `Omission::BindingResources` only for non-HTTP/MCP resource kinds (if any exist) or
    deleted connections.

### Focused checks (Batch 02C)
- End-to-end blueprint tests (`blueprint_binding_resources_`):
  - One carried procedure bound to two desks (`billing-eu` → `stripe-eu`, `billing-us` →
    `stripe-us`) executes against the respective test servers with zero YAML duplication.
  - Re-pointing a slot via blueprint updates the binding configuration cleanly.
  - Kind mismatch (`http` slug on `mcp` slot), missing required slot, or out-of-unit connection
    refuses during `plan` and `apply`.
  - Export → re-plan produces 0 operations, including after renaming an HTTP connection slug.
  - A procedure published in the workflow editor exports its `operations` and re-plans to 0
    operations, the same as one published by a blueprint.
  - After an MCP connection a version captured from is soft-deleted and a new connection takes
    its slug, export reports `Omission::ProcedureOperation` and never names the new connection.
  - Competing connection move-out-of-unit racing `apply_blueprint` is refused with no partial write.

## Exit criteria

Human blueprints can carry, compile, publish, bind, and round-trip slot-based YAML procedures with
HTTP and MCP operations and per-desk resource slot bindings by slug, enforced by the same
unit-reach and policy checks as the workflow editor. Every publisher saves its selections through
`definitions::publish_on`, so editor-published procedures export as losslessly as
blueprint-published ones.
