# Phase `p02` Task Record — Blueprint slot bindings and publish-time operations (Option 1)

## Metadata
- **Plan:** `blueprint-integration-portability` (`/Users/mac02/dev/openbot/plan/blueprint-integration-portability/README.md`)
- **Phase ID:** `p02`
- **Source requirements:** `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/02-blueprint-slot-bindings-and-operations.md`
- **Workflow:** `implement-neon-reviewed-2-4`
- **Record root:** `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/phases/p02/docs`
- **Root / Author (A):** conversation `4e78c7e6-76df-4a44-9611-ca4e1c2c19a4`, Gemini 4 Neon (High)
- **Reviewer (B):** conversation `c3870082-ce27-4f7b-a194-d842b993545b`, fallback Gemini 4 Neon (High) via `invoke_subagent` (`TypeName: "reviewer"`, `Model: "inherit"`, `Workspace: "inherit"`) because `agy usage --json` at 2026-12-06T10:59Z reported `Claude and GPT models` `3p-weekly` = `0%` (`remaining_fraction: 0`, resets `2026-12-12T12:10:26Z`), `3p-5h` = `disabled` (`remaining_fraction: 0.882`).
- **Context handling:** Antigravity host-default auto-compaction (~512k); no 75% auto-compaction override available.
- **Worktree / branch:** `/Users/mac02/dev/openbot`, branch `main`
- **Starting commit / review base:** `3a1ea719f1318a87e442844466ec99d64fb4d105` (with accepted Phase `p01` working tree, accepted digest `85dfccfae52f6e89a84ede1ba41981302b2b064c37b22e194a9d903b88b8f406`)
- **Current HEAD / digest:** `fe8f570530c427bd89fbaed532213da5c967b6cf488e047be33e5731a4c572ba` (snapshot `BIP-P02-B1-R2`)
- **Snapshot exclusions:** `plan/blueprint-integration-portability/COORDINATION.md`, `plan/blueprint-integration-portability/phases/p01/docs`, `plan/blueprint-integration-portability/phases/p02/docs`
- **Preserved pre-existing changes:**
  - `.trail/learnings/2026-11-24-customer-and-prospect-records-need-a-mac02.md`
  - `.trail/learnings/2026-11-24-prospect-records-and-campaign-tracking-belong-mac02.md`
  - `.trail/learnings/2026-11-25-customer-records-and-the-visitor-cookie-mac02-2.md`
  - `.trail/learnings/2026-11-25-customer-records-and-the-visitor-cookie-mac02.md`
- **Prerequisites:** Phase `p01` (`accepted in phase`, digest `85dfccfae52f6e89a84ede1ba41981302b2b064c37b22e194a9d903b88b8f406`, `BIP-P01-B1-R2` PASS).
- **Plan coordination:** `/Users/mac02/dev/openbot/plan/blueprint-integration-portability/COORDINATION.md` (last checked rev `2`; applicable notices: none).
- **Resources:** Local PostgreSQL (`open_bots_openbot` / `open_bots_openbot_test` via `.env`, plus `own_database()` where needed).
- **Status:** `accepted in phase` (`BIP-P02-D1` r2 PASSED; `BIP-P02-B1-R2` explicit PASS via `BIP-P02-B1-R2-N1`, verified snapshot digest `fe8f570530c427bd89fbaed532213da5c967b6cf488e047be33e5731a4c572ba`; Reviewer B terminated at phase boundary).

---

## Architecture Gate: `BIP-P02-D1` (Revision 2 — supersedes Revision 1)

> **Revision 2 amendments (addressing `BIP-P02-D1-R1-F1..F5` and adopting `S1..S2`):**
> - **F1:** `http_publication::capture_on` and `mcp_publication::capture_on` take `&mut PgConnection`, `CaptureLockMode { ReadOnly, ForShare }` (avoiding `FOR SHARE` inside `plan_inputs`'s `READ ONLY` transaction), and `DefinitionReachTarget { Workflow(PublicationReach), ExplicitUnit(DepartmentId) }` (avoiding `default_unit` fallback for new carried procedures). `CarriedSource` carries `unit_chain: Vec<DepartmentSlug>` (stating unit up to blueprint root) so nested new units resolve their nearest existing ancestor (or `scope.target`).
> - **F2:** `slot_name` CHECK constraint updated to `octet_length(slot_name) BETWEEN 1 AND 128` on both selection tables, matching `ResourceName::MAX_NAME_BYTES`.
> - **F3:** `definitions::publish_on` runs an under-lock `verify_selections_on(tx, command)` check before `insert_version`, returning `AppError::Conflict` if any selected HTTP/MCP connection or operation was deleted, soft-deleted, disabled, unready, revoked, or moved out of reach between capture and commit.
> - **F4:** `ProcedureChanges.operations` typed as `Option<Change<Option<Vec<ProcedureOperationSpec>>>>`; `ResolvedBindingResource` is a typed enum (`Http { id, slug: HttpConnectionSlug }`, `Mcp { id, slug: McpConnectionSlug }`, `Opaque { id }`); `desk_bindings` resolves live resource UUIDs directly in SQL for both export and plan.
> - **F5:** Added `docs/blueprints.md` (+ `docs_fields_tests.rs`), `WorkflowTemplate::resource_requirements()`, and `AppError::ResourceOutsideUnit(_)` -> `ApplyRefusal::Operation` in `blueprint_apply/mod.rs` to Affected Contracts.
> - **S1 & S2:** `blueprint_plan.rs` computes `ready: bool` matching `http::status_on`/`mcp::status_on` (including owned-bearer secret / integration grant readiness and MCP live grants); `blueprint_bindings.rs` uses one shared batched `version_selections_on` helper; `preview::callouts` calls out `CreateProcedure`/`UpdateProcedure` `operations`; `spec.resources` validation applies uniformly to all binding forms (`Responder`, `Template`, `Procedure`), rejecting extra slots, non-`http`/`mcp` required slots, and checking slot+kind preservation when `resources` is omitted on update.

This batch (`BIP-P02-B1`, combining cohesive sub-batches 02A + 02B + 02C) introduces two new database tables with `ON DELETE SET NULL (connection_id)`, changes the shared publish transaction boundary (`PublishedCommand` / `definitions::publish_on`), adds a new `Omission::ProcedureOperation` variant, and extends `ProcedureSpec.operations` and `BindingSpec.resources` across document, planner, apply, and export. All consequential decisions are gated together below before dependent implementation.

### D1.1 — Document schema & canonicalization (`ProcedureSpec.operations` & `BindingSpec.resources`)
- **Decision:**
  - Extend `ProcedureSpec` (`src/application/blueprint/document/bindings.rs`) with:
    ```rust
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub operations: Option<Vec<ProcedureOperationSpec>>,
    ```
    where `ProcedureOperationSpec` deserializes via `#[serde(try_from = "RawProcedureOperation", into = "RawProcedureOperation")]` with `#[serde(deny_unknown_fields)]`:
    - `slot: Option<ResourceName>` (optional for `http`, matching `HttpPublicationSelection.slot`; **required** for `mcp`, matching `McpPublicationSelection.slot`).
    - `target: ProcedureOperationTarget` (`Http(HttpGrant)` or `Mcp(McpGrant)`), enforcing **exactly one** of `http` or `mcp` and refusing explicit `null` via `present`.
  - Extend `BindingSpec` (`src/application/blueprint/document/bindings.rs`) with:
    ```rust
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub resources: Option<BTreeMap<ResourceName, ConnectionRef>>,
    ```
    where `ConnectionRef` deserializes via `#[serde(try_from = "RawConnectionRef", into = "RawConnectionRef")]` with `#[serde(deny_unknown_fields)]`:
    - `Http(HttpConnectionSlug)` (`{ http: <slug> }`) or `Mcp(McpConnectionSlug)` (`{ mcp: <slug> }`), refusing both, neither, or `null`.
    - Absence of `resources` means "leave unchanged" on updates and "empty map" on creates; explicit `null` is refused.
  - Enforce parse bounds (`src/application/blueprint/parse.rs`):
    - `MAX_PROCEDURE_OPERATIONS = 32` per procedure.
    - `MAX_BINDING_RESOURCES = 16` per binding.
    - Unique `(slot, operation)` pairs within each `ProcedureSpec.operations`.
    - Validate `HttpConnectionSlug::parse` on every `HttpGrant.connection` and `ConnectionRef::Http(slug)`.
  - Canonicalization (`src/application/blueprint/canonical.rs`):
    - Sort each `ProcedureSpec.operations` by `(slot.as_deref().unwrap_or(""), kind_rank, connection, operation)` (`http = 0`, `mcp = 1`) so digests and diffs are independent of input order.
    - `BTreeMap<ResourceName, ConnectionRef>` guarantees canonical slot key ordering on `BindingSpec.resources`.
- **Invariants & failure modes:**
  - Typed `{http: <slug>}` / `{mcp: <slug>}` eliminates slug ambiguity when a company has both an HTTP and an MCP connection with the same slug, and allows immediate slot `kind` compatibility checks.
  - Explicit `null` on `operations` or `resources` is refused consistently with Blueprint v1 omission semantics.
  - Duplicate `(slot, operation)` pairs, MCP entries missing `slot`, or entries exceeding bounds are refused at parse before any DB read.

### D1.2 — Normalized publish-time selection tables & connection deletion/soft-delete semantics
- **Decision:**
  - Edit `migrations/20260817000000_init_schema.sql` in place (no backward compatibility; reset DBs) to add:
    - `public.workflow_version_http_selections`:
      - `company_id uuid NOT NULL`
      - `version_id uuid NOT NULL`
      - `position smallint NOT NULL` (`CHECK (position >= 0 AND position < 256)`)
      - `slot_name text NULL` (`CHECK (slot_name IS NULL OR (octet_length(slot_name) BETWEEN 1 AND 128))`)
      - `connection_id uuid NULL`
      - `operation_name text NOT NULL` (`CHECK (octet_length(operation_name) BETWEEN 1 AND 128)`)
      - `PRIMARY KEY (company_id, version_id, position)`
      - `FOREIGN KEY (company_id, version_id) REFERENCES public.workflow_versions(company_id, id) ON DELETE CASCADE`
      - `FOREIGN KEY (company_id, connection_id) REFERENCES public.workflow_http_connections(company_id, id) ON DELETE SET NULL (connection_id)`
    - `public.workflow_version_mcp_selections`:
      - `company_id uuid NOT NULL`
      - `version_id uuid NOT NULL`
      - `position smallint NOT NULL` (`CHECK (position >= 0 AND position < 256)`)
      - `slot_name text NOT NULL` (`CHECK (octet_length(slot_name) BETWEEN 1 AND 128)`)
      - `connection_id uuid NULL`
      - `tool_name text NOT NULL` (`CHECK (octet_length(tool_name) BETWEEN 1 AND 128)`)
      - `PRIMARY KEY (company_id, version_id, position)`
      - `FOREIGN KEY (company_id, version_id) REFERENCES public.workflow_versions(company_id, id) ON DELETE CASCADE`
      - `FOREIGN KEY (company_id, connection_id) REFERENCES public.company_mcp_connections(company_id, id) ON DELETE SET NULL (connection_id)`
- **Invariants & failure modes:**
  - Composite tenant-scoped FKs prove both `version_id` and `connection_id` belong to `company_id`.
  - Deleting a captured connection row (`DELETE`) succeeds and nulls only `connection_id`, leaving `company_id`, the selection row, and the published `workflow_versions` row intact.
  - Renaming a connection's `slug` projects the current slug on export because only `connection_id` is stored.
  - **Soft-deleted MCP connections (`deleted_at IS NOT NULL`):** `delete_mcp_connection` soft-deletes and frees the slug for reuse without firing the FK. Export joins `company_mcp_connections` requiring `connection.deleted_at IS NULL`, treating a soft-deleted connection identically to `connection_id IS NULL` so it NEVER joins a newer connection that reused the slug.
  - **Missing-connection export omission:** When a procedure's latest published version has any selection whose `connection_id IS NULL` or whose MCP connection has `deleted_at IS NOT NULL`, the procedure is omitted from `unit.procedures` (its bindings still name it by id, matching `ProcedureLeftOut`) and `omitted` records `Omission::ProcedureOperation { procedure: Uuid, slot: Option<ResourceName>, operation: TypeName }` for each missing selection. All `Omission` consumers (`document/mod.rs`, `canonical.rs`, `export.rs`, `pages/company_departments/blueprint.rs`) are updated exhaustively.

### D1.3 — Single owner for saved selections: the shared publish path (`definitions::publish_on`)
- **Decision:**
  - Add pure application selection records in `src/application/workflow/lifecycle/contracts.rs`:
    - `PublishedHttpSelection { slot: Option<ResourceName>, connection_id: Uuid, operation_name: TypeName }`
    - `PublishedMcpSelection { slot: ResourceName, connection_id: Uuid, tool_name: TypeName }`
    - `PublicationSelections { http: Vec<PublishedHttpSelection>, mcp: Vec<PublishedMcpSelection> }`
  - Carry `pub selections: PublicationSelections` on `PublicationDependencies` and `PublishedCommand`.
  - `http_publication::capture_on` and `mcp_publication::capture_on` return resolved selections alongside `Vec<ToolSnapshot>`; `HttpPublicationDirectory`, `McpPublicationDirectory`, `ToolPublicationDirectory`, `AgentPublicationDirectory`, and `ChildPublicationDirectory` preserve and merge `selections` into `PublicationDependencies`.
  - `DefinitionService::compile` returns `(Arc<PublishedBundle>, PublicationSelections)` so `DefinitionService::publish` (workflow editor) attaches `selections` to `PublishedCommand`.
  - `provisioned_publication` takes `selections: PublicationSelections`; template copies and responders pass `PublicationSelections::default()`, while blueprint `publish_procedure_on` passes its captured selections.
  - `definitions::publish_on` runs `verify_selections_on(tx, command)` under the company lock (verifying every selected HTTP/MCP connection is still live, enabled, ready, non-deleted, and within the definition's `managing_department_id` reach, and every selected operation is non-revoked, granted for MCP, and matches the bundle's frozen `ToolSnapshot`, returning `AppError::Conflict` on any drift) and then writes `workflow_version_http_selections` and `workflow_version_mcp_selections` inside `insert_version` in the **same transaction** as `workflow_versions`, using deterministic canonical order (`position = 0..N`). No publisher writes those tables directly.
- **Invariants & failure modes:**
  - Idempotent replay (`if let Some(saved) = read_publication(...)` in `publish_on`) returns `Ok(saved.bundle)` before `insert_version`, writing **zero** selection rows.
  - Editor-published procedures and blueprint-published procedures follow the exact same persistence path and export identically.
  - `position` fits `smallint` (`selections.len() <= 256` already bounded by `http_publication::capture_on` and `mcp_publication::capture_on`).

### D1.4 — Carried procedure planning, slug capture, and unchanged comparison
- **Decision:**
  - Extend `CarriedSource` (`src/application/ports/blueprint.rs`) with `unit_chain: Vec<DepartmentSlug>` (stating unit first up to blueprint root) and `operations: Vec<ProcedureOperationSpec>`.
  - Replace `resources: bool` on `CarriedBundle`, `PublishedProcedure`, and `WorkflowTemplate::declares_resources()` with `resource_requirements: Vec<ResourceRequirement>` (`{ slot: ResourceName, kind: TypeName }`, directly from `bundle.compiled().graph().definition().resources`).
  - Add `operations: Option<Vec<ProcedureOperationSpec>>` to `PublishedProcedure` (`Some(canonical_ops)` when all selections resolve to live non-deleted connections; `None` when any selection's connection is missing/soft-deleted), `operations: Vec<ProcedureOperationSpec>` to `ProcedureContent`, and `operations: Option<Change<Option<Vec<ProcedureOperationSpec>>>>` to `ProcedureChanges` (so `from: None` -> `to: Some(vec![])` cleanly represents updating a procedure whose prior capture connection was deleted).
  - Refactor `http_publication::capture_on` and `mcp_publication::capture_on` to take `db: &mut PgConnection`, `target: DefinitionReachTarget` (`Workflow(PublicationReach)` or `ExplicitUnit(DepartmentId)`), and `locks: CaptureLockMode` (`ReadOnly` vs `ForShare` — no bool flags). `unit_resources::check_definition_reach_on` takes `DefinitionReachTarget` so `ExplicitUnit` checks `unit_reaches(company, unit, connection.unit_id)` directly without falling back to `default_unit`.
  - At plan time (`carried_procedure_on` in `src/adapters/persistence/workflow/provisioning_blueprint.rs`, running inside `plan_inputs`'s `REPEATABLE READ, READ ONLY` transaction):
    - Determine the effective managing unit: for an existing procedure, its `managing_department_id`; for a new procedure, the first existing unit in `unit_chain` (or `scope.target` if all units in `unit_chain` are newly created under `scope.target`).
    - Resolve each `ProcedureOperationSpec` by `(company_id, slug)` against live connections (`workflow_http_connections` / `company_mcp_connections WHERE deleted_at IS NULL`) using `CaptureLockMode::ReadOnly` (no `FOR SHARE` in `READ ONLY` tx!) and `DefinitionReachTarget::ExplicitUnit(managing_unit)`.
    - Pass resolved selections into `http::capture_on` and `mcp::capture_on` inside `procedure_bundle_on` (reusing `revoked_at IS NULL`, `HttpOperation::validate`, MCP `status_on`/`policy_on`, and reach checks!).
    - Any resolution/readiness/reach/operation error returns a typed `CarriedDiagnostic` carrying field path `operations[<i>]` so `plan/procedures.rs` emits refusal path `unit.procedures[<id>].operations[<i>]` (or `.connection`/`.operation`) and writes zero rows.
  - At apply time (`publish_procedure_on`):
    - After `save_draft_on` establishes the definition and its `managing_department_id`, resolve `carried.content.operations` by `(company_id, slug)` under the apply transaction lock using `CaptureLockMode::ForShare` and `DefinitionReachTarget::ExplicitUnit(managing_unit)`, run `procedure_bundle_on` (capturing `ToolSnapshot`s + `PublicationSelections`), and publish through `provisioned_publication` -> `definitions::publish_on`.
    - Classify `AppError::ResourceOutsideUnit(_)` as `ApplyRefusal::Operation` in `src/adapters/persistence/blueprint_apply/mod.rs` so apply-time reach refusals never escape as raw errors.
  - Unchanged comparison (`plan/procedures.rs`):
    - A carried procedure matches its live publication (plans 0 operations) iff `title`, `description`, `source`, AND canonical `operations` match `published.operations == Some(canonical_spec_ops)`.
    - Note: per `B2-F1`, unchanged check runs BEFORE consulting `carried.compiled` so an unchanged procedure plans 0 operations without failing on unrelated compile restrictions; however, if live `published.operations` is `None` (a capture connection was deleted), it is NOT equal and must recompile/update with the stated operations.

### D1.5 — Runtime `BindingSpec.resources`, planning, apply, callouts, and export
- **Decision:**
  - Replace `PlanBinding.resources: bool` (`src/application/ports/blueprint.rs`) with `pub resources: BTreeMap<ResourceName, LiveBindingResource>` where:
    - `LiveBindingResource::Http { id: Uuid, slug: HttpConnectionSlug }`
    - `LiveBindingResource::Mcp { id: Uuid, slug: McpConnectionSlug }`
    - `LiveBindingResource::Opaque { id: Uuid }` (non-HTTP/MCP kind or deleted/missing connection)
  - `desk_bindings` (`src/adapters/persistence/blueprint_bindings.rs`) resolves live binding resource UUIDs directly in SQL (joining `workflow_http_connections` and `company_mcp_connections WHERE deleted_at IS NULL`) into `BTreeMap<ResourceName, LiveBindingResource>` for BOTH export and plan, eliminating any read-order dependency with `blueprint_plan::http_connections`/`mcp_connections`.
  - Extend `PlanInputs` connection records (`HttpConnectionRecord`, `McpConnectionRecord`) with `pub ready: bool` computed identically to `http::status_on` / `mcp::status_on` (enabled, owned-bearer secret present when required, integration grant ready, and live `company_mcp_tool_grants` for MCP) so planner refuses unready connections cleanly during `plan` as well as `apply`!
  - Collect all HTTP/MCP connection slugs from `BindingSpec.resources` into `PlanNames.http_connections` / `PlanNames.mcp_connections`.
  - Extend `Operation::CreateBinding` and `BindingChanges` (`src/application/blueprint/operation.rs`) with a typed enum `ResolvedBindingResource`:
    - `Http { id: RuntimeResourceId, slug: HttpConnectionSlug }`
    - `Mcp { id: RuntimeResourceId, slug: McpConnectionSlug }`
    - `Opaque { id: RuntimeResourceId }` (used only in `BindingChanges.resources.from` when replacing a previously opaque or deleted connection)
    - `CreateBinding`: `pub resources: BTreeMap<ResourceName, ResolvedBindingResource>`
    - `BindingChanges`: `pub resources: Option<Change<BTreeMap<ResourceName, ResolvedBindingResource>>>`
    - `preview::callouts` calls out bound/changed binding `resources` slots AND `CreateProcedure`/`UpdateProcedure` `operations` (slot, kind, connection slug, access level when present, operation).
  - Planner validation (`src/application/blueprint/plan/bindings.rs`):
    - Applies uniformly across ALL binding forms (`Responder`, `Template`, `Procedure`).
    - On create: validate `spec.resources` (defaulting empty if `None`) against `resolved.resource_requirements`: refuse missing required slots, non-`http`/`mcp` required slots, unknown extra slots, kind mismatch (`http` slug on `mcp` slot or vice versa), unknown/disabled/unready connection slugs, or connections outside the **desk's unit reach** (`self.chain_of(desk.unit)`).
    - On update: if `spec.resources` is `None`, preserve live resources and verify every slot/kind in `resolved.resource_requirements` is still satisfied (and no extra slots remain); if `Some(stated)`, validate all slots/kinds/readiness/desk-unit-reach and record `changes.resources` when any slot binding changed (e.g. `stripe-eu` -> `stripe-us`, or replacing an `Opaque` slot).
    - On `run_as` change: keep `RefusalCode::BindingResources` refusal when the binding holds `Opaque` resources (or when `live.resources` is non-empty and unstated — preserving existing safety & tests); when `resources` are stated or empty, apply re-checks `check_readiness` + `check_run_as` under the transaction lock.
  - Apply (`src/adapters/persistence/blueprint_apply/bindings.rs` & `provisioning_blueprint.rs`):
    - Extend `StatedConfiguration` with `pub resources: Option<BTreeMap<ResourceName, RuntimeResourceId>>`.
    - Update `prepared_configuration` to accept `resources` (`Some(map)` sets `BindingConfiguration.resources`; `None` defaults empty on create and preserves `current.configuration.resources()` on update; `ConfiguredBinding::new` enforces exact slot coverage).
    - `configure_binding_on` -> `save_binding_on` already enforces `resources::check_readiness` (`authorize_use_on`, `check_connection_unit_on`, readiness, supported contracts) inside the apply transaction under the company lock, guaranteeing that a competing connection move-out-of-unit or slug rename either commits before apply's re-plan (causing refusal with zero partial write) or blocks until apply commits consistently.
  - Export (`src/adapters/persistence/blueprint_bindings.rs`, `src/application/blueprint/export.rs`):
    - Use one shared batched `version_selections_on` helper in `blueprint_bindings.rs` for both `unit_procedures` (export) and `procedures` (plan).
    - Export `ProcedureSpec.operations` from `workflow_version_http_selections` + `workflow_version_mcp_selections` joined to live non-deleted connections; if any selection lacks a live connection, omit the procedure and emit `Omission::ProcedureOperation`.
    - Export `BindingSpec.resources` from `workflow_binding_revisions.resources` joined to live `workflow_http_connections` and live (`deleted_at IS NULL`) `company_mcp_connections`.
    - Emit `Omission::BindingResources` only when a binding holds an `Opaque` resource (non-HTTP/MCP kind or deleted/missing connection).

### Affected Contracts & Consumer Inventory
| Changed contract / value | Producers, consumers, wrappers, equivalent surfaces | Inherited obligations / disposition | Focused checks |
| --- | --- | --- | --- |
| `ProcedureSpec.operations`, `BindingSpec.resources`, `Omission::ProcedureOperation` | `blueprint/document/bindings.rs`, `document/mod.rs`, `canonical.rs`, `parse.rs`, `export.rs`, `plan/`, `operation.rs`, `preview.rs`, `docs/blueprints.md`, `docs_fields_tests.rs`, `pages/company_departments/blueprint.rs` | Exhaustive match updates; canonical digest stability; update `docs/blueprints.md` and `docs_fields_tests.rs` parity tables | `blueprint_doc_operations_`, `blueprint_doc_resources_`, `docs_fields` |
| `workflow_version_http_selections`, `workflow_version_mcp_selections` | `migrations/20260817000000_init_schema.sql`, `definitions::publish_on`, `blueprint_bindings::version_selections_on`, `unit_procedures`, `procedures` | Composite tenant FKs; `slot_name` `1..=128`; `ON DELETE SET NULL (connection_id)`; soft-deleted MCP ignored on export; under-lock `verify_selections_on`; reset DBs & `sqlx prepare` | `blueprint_carried_operations_` (schema delete + editor publish + replay + under-lock drift) |
| `PublicationDependencies`, `PublishedCommand`, `provisioned_publication`, `DefinitionService::publish` | `workflow/lifecycle/{contracts,definitions,provisioned}.rs`, `adapters/persistence/workflow/{definitions,http_publication,mcp_publication,tool_publication,agent_publication,child_publication,step_builtins,provisioning_blueprint,provisioning_native,rows}.rs`, tests | Single writer `definitions::publish_on`; replay writes zero rows; template copies/responders write zero rows | `blueprint_carried_operations_`, workflow publish tests |
| `CarriedSource`, `CarriedBundle`, `PublishedProcedure`, `WorkflowTemplate`, `PlanBinding`, `StatedConfiguration`, `ApplyRefusal` | `ports/blueprint.rs`, `workflow/templates/catalogue.rs`, `blueprint_plan.rs`, `blueprint_bindings.rs`, `provisioning_blueprint.rs`, `blueprint/plan/{procedures,bindings}.rs`, `blueprint_apply/{mod,procedures,bindings}.rs` | Full slot + kind + readiness + unit-reach enforcement in both plan and apply; `AppError::ResourceOutsideUnit` -> `ApplyRefusal::Operation` | `blueprint_carried_operations_`, `blueprint_binding_resources_` |

### Acceptance Mapping (Verification Plan for `BIP-P02-B1`)
| Criterion / source | Production path and case | Decisive assertion | Actual check / evidence | Status |
| --- | --- | --- | --- | --- |
| 02A-1: Document parse & canonicalization | `parse`, `canonical::normalize`, `canonical::document_digest` for `ProcedureSpec.operations` and `BindingSpec.resources` | Valid YAML/JSON round-trip; rejects `null`, both `http`+`mcp`, MCP missing `slot`, duplicate `(slot, operation)`, bounds >32/>16; digest identical regardless of operation order | `blueprint_doc_operations_`, `blueprint_doc_resources_`, `blueprint_docs_fields_` (`logs/p02-focused-tests.txt`, PASS) | VERIFIED |
| 02B-1: Carried HTTP/MCP compilation & live execution | `carried_procedure_on`, `publish_procedure_on`, `definitions::publish_on`, `HttpRuntime`, `McpRuntime` | Carried HTTP procedure compiles, publishes, executes real `http.request` against local HTTP test server; carried MCP procedure compiles, publishes, executes real `mcp.call` against local MCP test server | `blueprint_carried_operations_compile_publish_execute_http_and_mcp` (`logs/p02-focused-tests.txt`, PASS) | VERIFIED |
| 02B-2: Carried procedure refusals & unchanged no-op | `carried_procedure_on`, `plan/procedures.rs` | Unknown slug, revoked operation, disabled/unready connection, or out-of-unit connection refuses `plan` with `operations[<i>]` field path and writes 0 rows; unchanged procedure plans 0 operations | `blueprint_carried_operations_refusals_report_paths_and_write_nothing`, `blueprint_carried_operations_compile_publish_execute_http_and_mcp` (`logs/p02-focused-tests.txt`, PASS) | VERIFIED |
| 02B-3: Schema `ON DELETE SET NULL` & shared publish path | `workflow_version_*_selections`, `DefinitionService::publish`, `definitions::publish_on` | SQL `DELETE` of captured HTTP connection succeeds, sets `connection_id = NULL`, retains version & `company_id`; editor publish with 1 HTTP + 1 MCP saves both selection rows; replayed publish writes none; under-lock drift returns `Conflict` | `blueprint_carried_operations_schema_delete_editor_publish_replay_and_drift` (`logs/p02-focused-tests.txt`, PASS) | VERIFIED |
| 02C-1: Multi-desk slot reuse & re-pointing | `plan/bindings.rs`, `blueprint_apply/bindings.rs`, `configure_binding_on` | One carried procedure bound to `billing-eu` -> `stripe-eu` and `billing-us` -> `stripe-us` executes against respective local servers (0 cross hits) with 1 YAML copy; re-pointing updates binding cleanly | `blueprint_binding_resources_multi_desk_reuse_repoint_and_refusals` (`logs/p02-focused-tests.txt`, PASS) | VERIFIED |
| 02C-2: Binding resource refusals & competing move race | `plan/bindings.rs`, `save_binding_on` (`check_readiness`), `apply_blueprint` | Kind mismatch (`http` on `mcp` slot), missing required slot, unknown extra slot, or out-of-unit connection refused at `plan` and `apply`; competing connection move-out-of-unit racing `apply_blueprint` refused with no partial write | `blueprint_binding_resources_multi_desk_reuse_repoint_and_refusals`, `blueprint_binding_resources_competing_move_out_of_unit_refused_atomically` (`logs/p02-focused-tests.txt`, PASS) | VERIFIED |
| 02C-3: Lossless export, slug rename, editor export, soft-deleted MCP omission | `blueprint_bindings.rs`, `export.rs`, `plan/` | Export -> re-plan yields 0 ops before and after renaming HTTP connection slug; editor-published procedure exports `operations` and re-plans to 0 ops; soft-deleted MCP connection whose slug is reused by a new connection emits `Omission::ProcedureOperation` and never names the new connection | `blueprint_binding_resources_export_roundtrip_slug_rename_and_soft_delete_mcp` (`logs/p02-focused-tests.txt`, PASS) | VERIFIED |

## Check Results
- `printf 'y\n' | ./scripts/reset-db.sh --all`: PASS (`Applied 20260817000000/migrate init schema`).
- `cargo fmt --all -- --check && git diff --check && SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`: PASS (`logs/sqlx-prepare-check.txt`).
- `cargo clippy --locked --offline --all-targets -- -D warnings`: PASS (`logs/clippy.txt`).
- `cargo test --lib -- blueprint_doc_operations_ blueprint_doc_resources_ blueprint_docs_fields_ blueprint_carried_operations_ blueprint_binding_resources_ blueprint_export_ blueprint_plan_ blueprint_apply_ blueprint_binding_ blueprint_procedure_ blueprint_roundtrip_`: PASS (118 passed, 0 failed, 5 ignored; `logs/p02-focused-tests.txt`).
- `cargo test --lib -- workflow_http_ workflow_mcp_`: PASS (61 passed, 0 failed; `logs/workflow-http-mcp-tests.txt`).
- Evidence manifest: `logs/BIP-P02-B1-R1.evidence.json` (snapshot digest `5a9aaf01240ac5e17df9120e0c816a9a8294c52d98b22fdf51f6b92869289368`).
- **R2 fixes (`BIP-P02-B1-R1-F1`, `F2`, `S1`):**
  - `F1`: `src/application/blueprint/export.rs` omits `BindingSpec.resources` whole (`None`) whenever `has_opaque_resources` is true; asserted in `export_tests.rs` and `blueprint_binding_resources_export_roundtrip_slug_rename_and_soft_delete_mcp` (including clean re-plan with 0 refusals).
  - `F2`: `blueprint_binding_resources_competing_move_out_of_unit_refused_atomically` retains the deterministic post-preview move-then-apply refusal check and adds a real concurrent competing-claimant test (`tokio::sync::Barrier` + `tokio::join!` racing `move_http` against `apply_as` with timeout & atomic invariant checks).
  - `S1`: Updated `version_selections_on` in `src/adapters/persistence/blueprint_bindings.rs` to use full-word SQL aliases (`AS selection`, `AS connection`).
  - R2 re-verification (`fe8f570530c427bd89fbaed532213da5c967b6cf488e047be33e5731a4c572ba`): `cargo fmt --all -- --check`, `git diff --check`, `cargo clippy --locked --offline --all-targets -- -D warnings` (`logs/p02-r2-clippy.txt`), and 22 focused tests (`logs/p02-r2-tests.txt`, 22 passed, 0 failed) all PASS. Manifest: `logs/BIP-P02-B1-R2.evidence.json`.
